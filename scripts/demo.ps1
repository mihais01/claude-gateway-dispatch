#Requires -Version 7.0
<#
.SYNOPSIS
    Step 3 demo: remote permission approval and pairing with Claude Remote Control.

.DESCRIPTION
    Builds the Rust workspace if needed, starts crc-backend with a local
    listener (loopback) and an authenticated remote listener (Tailscale unless
    -LoopbackOnly), creates a synthetic project in %TEMP%\crc-demo, writes
    project-scoped hooks pointing at crc-hook, and prints a single-use pairing
    code for the phone dashboard.

    Then it runs a harmless Claude Code print-mode session that asks permission
    to write permission-demo.txt. The PermissionRequest hook blocks on the
    backend; approve or reject it from the dashboard (PC or paired phone), or
    use -AutoDecision approve|reject to resolve it automatically through the
    remote API for smoke testing.

    Nothing in this repository or your global Claude configuration is edited.
    Environment variables (gateway URL/model/token) are read from your existing
    ~/.claude/settings.json into the child process only, without printing them.

.PARAMETER Port
    TCP port for both listeners (default 8787).

.PARAMETER LoopbackOnly
    Do not bind the remote authenticated listener to the Tailscale address.

.PARAMETER SkipClaude
    Start the backend, prepare the synthetic project, print the pairing code,
    and skip the Claude permission session.

.PARAMETER AutoDecision
    interactive (default) waits for a dashboard/phone decision; approve or
    reject resolves the pending interaction automatically through the remote
    (authenticated) API using a temporary paired demo device.
#>
[CmdletBinding()]
param(
    [int]$Port = 8787,
    [switch]$LoopbackOnly,
    [switch]$SkipClaude,
    [ValidateSet('interactive', 'approve', 'reject')]
    [string]$AutoDecision = 'interactive'
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$demoDir = Join-Path $env:TEMP 'crc-demo'
$projectDir = Join-Path $demoDir 'crc-permission-demo'
New-Item -ItemType Directory -Force -Path $demoDir | Out-Null

$backendExe = Join-Path $root 'target\debug\crc-backend.exe'
$hookExe = Join-Path $root 'target\debug\crc-hook.exe'
$uiaExe = Join-Path $root 'target\debug\crc-uia.exe'
if (-not (Test-Path $backendExe) -or -not (Test-Path $hookExe) -or -not (Test-Path $uiaExe)) {
    Write-Host 'Building workspace...'
    Push-Location $root
    try {
        cargo build --workspace
        if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
    }
    finally { Pop-Location }
}

function Test-Health {
    try {
        $h = Invoke-RestMethod -Uri "http://127.0.0.1:$Port/api/v1/health" -TimeoutSec 1
        return $h.status -eq 'ok'
    }
    catch { return $false }
}

# --- Network binding: loopback always, Tailscale interface for phone access ---
$tsIp = $null
if (-not $LoopbackOnly) {
    try {
        $candidate = (& tailscale ip -4 2>$null | Select-Object -First 1)
        if ($candidate) { $candidate = $candidate.Trim() }
        if ($candidate -match '^100\.') { $tsIp = $candidate }
    }
    catch { $tsIp = $null }
}

$pidFile = Join-Path $demoDir 'backend.pid'
$dataDir = Join-Path $demoDir 'data'
$logDir = Join-Path $demoDir 'logs'

if (-not (Test-Health)) {
    # Keep demo persistence isolated from the user's real application data.
    Remove-Item -Recurse -Force $dataDir -ErrorAction SilentlyContinue
    Remove-Item -Recurse -Force $logDir -ErrorAction SilentlyContinue
    $env:CRC_DATA_DIR = $dataDir
    $env:CRC_LOG_DIR = $logDir
    $env:CRC_BIND_LOCAL = "127.0.0.1:$Port"
    if ($tsIp) { $env:CRC_BIND_REMOTE = "${tsIp}:$Port" }
    else { Remove-Item Env:CRC_BIND_REMOTE -ErrorAction SilentlyContinue }
    $env:CRC_INTERACTION_TTL_MS = '180000'
    $env:CRC_PAIRING_TTL_MS = '600000'
    $env:CRC_UIA_COMMAND = $uiaExe

    # No stdio redirection: keeps the backend detached from the caller's pipes.
    $proc = Start-Process -FilePath $backendExe -WorkingDirectory $root -WindowStyle Hidden -PassThru
    Set-Content -Path $pidFile -Value $proc.Id -Encoding ascii

    $ok = $false
    for ($i = 0; $i -lt 40; $i++) {
        if (Test-Health) { $ok = $true; break }
        Start-Sleep -Milliseconds 150
    }
    if (-not $ok) { throw "crc-backend did not become healthy on 127.0.0.1:$Port (port in use?)" }
}
elseif (Test-Path $pidFile) {
    Write-Host "Backend already running on port $Port (pid $(Get-Content $pidFile))."
}

$localBase = "http://127.0.0.1:$Port"
$remoteBase = if ($tsIp) { "http://${tsIp}:$Port" } else { $localBase }

# --- Synthetic demo project with project-scoped hooks (no global edits) ---
if (Test-Path $projectDir) { Remove-Item -Recurse -Force $projectDir }
New-Item -ItemType Directory -Force -Path (Join-Path $projectDir '.claude') | Out-Null
Set-Content -Path (Join-Path $projectDir 'README.md') -Value '# CRC permission demo project' -Encoding utf8
Push-Location $projectDir
try {
    git init -q 2>$null
    git -c user.name='Demo' -c user.email='demo@example.invalid' add -A 2>$null
    git -c user.name='Demo' -c user.email='demo@example.invalid' commit -q -m 'demo project' 2>$null
}
finally { Pop-Location }

$hookEvents = @(
    'SessionStart', 'UserPromptSubmit', 'PreToolUse', 'PostToolUse',
    'PostToolUseFailure', 'PermissionRequest', 'Notification', 'Stop',
    'StopFailure', 'TaskCompleted', 'SubagentStart', 'SubagentStop', 'SessionEnd'
)
$hookCommand = '"' + $hookExe + '"'
$hooks = [ordered]@{}
foreach ($ev in $hookEvents) {
    $hooks[$ev] = @(@{ matcher = ''; hooks = @(@{ type = 'command'; command = $hookCommand }) })
}
@{ hooks = $hooks } | ConvertTo-Json -Depth 12 |
    Set-Content -Path (Join-Path $projectDir '.claude\settings.json') -Encoding utf8

# --- Pairing code for the phone ---
$challenge = Invoke-RestMethod -Method Post -Uri "$localBase/api/v1/pairing/challenges"
$expiresInMinutes = [math]::Round(($challenge.ttl_ms / 1000) / 60, 1)

Write-Host ''
Write-Host "Pairing code: $($challenge.code)   (single-use, valid for $expiresInMinutes minutes)"
Write-Host "Dashboard on this PC:           $localBase/"
if ($tsIp) { Write-Host "Dashboard on phone (Tailscale): $remoteBase/  -> enter the pairing code" }
else { Write-Host 'Tailscale address unavailable; remote listener not bound.' }
Write-Host ''

if ($SkipClaude) {
    if (Test-Path $pidFile) {
        Write-Host "Backend pid file: $pidFile"
        Write-Host "Stop backend with: Stop-Process -Id (Get-Content `"$pidFile`")"
    }
    exit 0
}

# --- Run a harmless Claude session that needs permission ---
$env:CRC_BACKEND_URL = $localBase
$env:CRC_INTERACTION_TIMEOUT_MS = '175000'
$claudeExe = $null
try { $claudeExe = (Get-Command claude -ErrorAction Stop).Source } catch { $claudeExe = $null }
if (-not $claudeExe) {
    Write-Host 'Claude CLI not found on PATH; skipping the permission session.'
    exit 0
}
$userSettings = Join-Path $HOME '.claude\settings.json'
if (Test-Path $userSettings) {
    $cfg = Get-Content -Raw $userSettings | ConvertFrom-Json
    if ($cfg.env) {
        foreach ($prop in $cfg.env.PSObject.Properties) {
            Set-Item -Path "Env:$($prop.Name)" -Value $prop.Value
        }
    }
}

$targetFile = Join-Path $projectDir 'permission-demo.txt'
if (Test-Path $targetFile) { Remove-Item -Force $targetFile }
$prompt = 'Use the Bash tool to create a file by running: echo demo > permission-demo.txt. Then reply exactly: permission-demo-done.'
$outFile = Join-Path $demoDir 'permission-session.out.txt'
$errFile = Join-Path $demoDir 'permission-session.err.txt'
Write-Host 'Starting Claude Code session; it will block on a permission request...'
$claude = Start-Process -FilePath $claudeExe -WorkingDirectory $projectDir `
    -ArgumentList @('-p', "`"$prompt`"", '--permission-mode', 'default') `
    -RedirectStandardOutput $outFile -RedirectStandardError $errFile -WindowStyle Hidden -PassThru

# Wait for the pending permission interaction to appear.
$interaction = $null
$deadline = (Get-Date).AddSeconds(45)
while ((Get-Date) -lt $deadline) {
    try {
        $pending = Invoke-RestMethod -Uri "$localBase/api/v1/interactions?status=pending"
        $interaction = @($pending.interactions | Where-Object { $_.kind -eq 'permission' -and $_.tool_name -eq 'Bash' }) | Select-Object -First 1
    }
    catch { $interaction = $null }
    if ($interaction) { break }
    if ($claude.HasExited) { break }
    Start-Sleep -Milliseconds 250
}

if (-not $interaction) {
    Write-Host 'No pending permission interaction appeared. Claude session output:'
    if (Test-Path $outFile) { Get-Content $outFile | ForEach-Object { Write-Host "  $_" } }
    if (Test-Path $errFile) { Get-Content $errFile | ForEach-Object { Write-Host "  $_" } }
    if (-not $claude.HasExited) { try { $claude.WaitForExit(5000) | Out-Null } catch {}; if (-not $claude.HasExited) { $claude.Kill() } }
    exit 1
}

Write-Host "Pending permission: $($interaction.tool_name) - $($interaction.summary)"
Write-Host "Interaction id: $($interaction.id)"

if ($AutoDecision -eq 'interactive') {
    Write-Host 'Approve or reject it in the dashboard (PC or paired phone). Waiting...'
}
else {
    # Resolve through the authenticated remote API using a temporary paired device.
    $deviceChallenge = Invoke-RestMethod -Method Post -Uri "$localBase/api/v1/pairing/challenges"
    $paired = Invoke-RestMethod -Method Post -Uri "$remoteBase/api/v1/pair/complete" `
        -ContentType 'application/json' -Body (@{ code = $deviceChallenge.code; device_name = 'demo-smoke-device' } | ConvertTo-Json)
    $headers = @{ Authorization = "Bearer $($paired.token)" }
    $body = @{ action = $AutoDecision; session_id = $interaction.session_id } | ConvertTo-Json
    if ($AutoDecision -eq 'reject') {
        $body = @{ action = 'reject'; session_id = $interaction.session_id; message = 'Rejected by demo smoke test' } | ConvertTo-Json
    }
    $resolved = Invoke-RestMethod -Method Post -Uri "$remoteBase/api/v1/interactions/$($interaction.id)/respond" `
        -Headers $headers -ContentType 'application/json' -Body $body
    Write-Host "Auto decision via authenticated remote API: $($resolved.interaction.status)"
}

# Wait for Claude to finish and the interaction to resolve.
$deadline = (Get-Date).AddSeconds(190)
while ((Get-Date) -lt $deadline) {
    if ($claude.HasExited) { break }
    try {
        $detail = Invoke-RestMethod -Uri "$localBase/api/v1/interactions/$($interaction.id)"
        if ($detail.interaction.status -ne 'PENDING') { break }
    }
    catch { }
    Start-Sleep -Milliseconds 300
}
try { $claude.WaitForExit(120000) | Out-Null } catch {}
if (-not $claude.HasExited) {
    Write-Host 'Timed out waiting for Claude session; stopping it.'
    try { $claude.Kill() } catch {}
}

Write-Host ''
Write-Host ("Claude output: {0}" -f ((Get-Content $outFile -ErrorAction SilentlyContinue) -join ' '))
if (Test-Path $errFile) {
    $errText = (Get-Content $errFile -ErrorAction SilentlyContinue | Where-Object { $_ -notmatch 'unrecognized_model' }) -join ' '
    if ($errText.Trim()) { Write-Host "Claude stderr: $errText" }
}
Write-Host ("permission-demo.txt exists: {0}" -f (Test-Path $targetFile))

Write-Host ''
Write-Host "Dashboard on this PC:           $localBase/"
if ($tsIp) { Write-Host "Dashboard on phone (Tailscale): $remoteBase/" }
if (Test-Path $pidFile) {
    Write-Host "Backend pid file: $pidFile"
    Write-Host "Stop backend with: Stop-Process -Id (Get-Content `"$pidFile`")"
}
