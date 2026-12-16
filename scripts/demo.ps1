#Requires -Version 7.0
<#
.SYNOPSIS
    Step 1 demo: stream real Claude Code hook events into the live web dashboard.

.DESCRIPTION
    Builds the Rust binaries if needed, starts crc-backend on loopback (and on
    the Tailscale interface unless -LoopbackOnly), creates a synthetic project
    in %TEMP%\crc-demo\project with project-scoped hooks pointing at crc-hook,
    runs two small Claude Code print-mode sessions against it, and leaves the
    backend running so the dashboard can be opened on the PC and on the phone.

    Nothing in the repository or in your global Claude configuration is edited.
    The demo reads environment variables (e.g. gateway URL/token) from your
    existing ~/.claude/settings.json into the child process only, without
    printing them.

.PARAMETER Port
    TCP port for the backend (default 8787).

.PARAMETER LoopbackOnly
    Do not bind the read-only dashboard to the Tailscale address.

.PARAMETER SkipClaude
    Start the backend and write the demo project config, but skip running the
    Claude Code sessions.
#>
[CmdletBinding()]
param(
    [int]$Port = 8787,
    [switch]$LoopbackOnly,
    [switch]$SkipClaude
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$demoDir = Join-Path $env:TEMP 'crc-demo'
$projectDir = Join-Path $demoDir 'project'
New-Item -ItemType Directory -Force -Path $demoDir | Out-Null

$backendExe = Join-Path $root 'target\debug\crc-backend.exe'
$hookExe = Join-Path $root 'target\debug\crc-hook.exe'
if (-not (Test-Path $backendExe) -or -not (Test-Path $hookExe)) {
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

if (-not (Test-Health)) {
    $env:CRC_BIND_LOCAL = "127.0.0.1:$Port"
    if ($tsIp) { $env:CRC_BIND_REMOTE = "${tsIp}:$Port" }
    else { Remove-Item Env:CRC_BIND_REMOTE -ErrorAction SilentlyContinue }

    # No stdio redirection: keeps the backend detached from the caller's pipes.
    $proc = Start-Process -FilePath $backendExe -WorkingDirectory $root -WindowStyle Hidden -PassThru
    Set-Content -Path $pidFile -Value $proc.Id -Encoding ascii

    $ok = $false
    for ($i = 0; $i -lt 40; $i++) {
        if (Test-Health) { $ok = $true; break }
        Start-Sleep -Milliseconds 150
    }
    if (-not $ok) {
        throw "crc-backend did not become healthy on 127.0.0.1:$Port (port in use?)"
    }
}
elseif (Test-Path $pidFile) {
    Write-Host "Backend already running on port $Port (pid $(Get-Content $pidFile))."
}

# --- Synthetic demo project with project-scoped hooks (no global edits) ---
if (Test-Path $projectDir) { Remove-Item -Recurse -Force $projectDir }
New-Item -ItemType Directory -Force -Path (Join-Path $projectDir '.claude') | Out-Null
Set-Content -Path (Join-Path $projectDir 'README.md') -Value '# CRC demo project' -Encoding utf8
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

# --- Run two concurrent Claude Code sessions through the existing environment ---
$env:CRC_BACKEND_URL = "http://127.0.0.1:$Port"
$claudeExe = $null
try { $claudeExe = (Get-Command claude -ErrorAction Stop).Source } catch { $claudeExe = $null }

if (-not $SkipClaude -and $claudeExe) {
    # Inherit your existing gateway/model environment without printing or storing it.
    $userSettings = Join-Path $HOME '.claude\settings.json'
    if (Test-Path $userSettings) {
        $cfg = Get-Content -Raw $userSettings | ConvertFrom-Json
        if ($cfg.env) {
            foreach ($prop in $cfg.env.PSObject.Properties) {
                Set-Item -Path "Env:$($prop.Name)" -Value $prop.Value
            }
        }
    }

    $prompt1 = 'Reply with exactly: hello from session one. Do not use any tools.'
    $prompt2 = 'Use the Bash tool to run: echo demo-ok. Then reply: done.'

    $out1 = Join-Path $demoDir 'session1.out.txt'; $err1 = Join-Path $demoDir 'session1.err.txt'
    $out2 = Join-Path $demoDir 'session2.out.txt'; $err2 = Join-Path $demoDir 'session2.err.txt'

    Write-Host 'Running two concurrent Claude Code sessions (print mode)...'
    $p1 = Start-Process -FilePath $claudeExe -WorkingDirectory $projectDir `
        -ArgumentList @('-p', "`"$prompt1`"") `
        -RedirectStandardOutput $out1 -RedirectStandardError $err1 -WindowStyle Hidden -PassThru
    $p2 = Start-Process -FilePath $claudeExe -WorkingDirectory $projectDir `
        -ArgumentList @('-p', "`"$prompt2`"", '--allowedTools', '"Bash(echo *)"') `
        -RedirectStandardOutput $out2 -RedirectStandardError $err2 -WindowStyle Hidden -PassThru

    foreach ($p in @($p1, $p2)) {
        if (-not $p.WaitForExit(120000)) {
            Write-Host "Claude session pid $($p.Id) timed out; stopping it."
            try { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } catch {}
        }
    }
    Write-Host ("Session 1 output: {0}" -f ((Get-Content $out1 -ErrorAction SilentlyContinue) -join ' '))
    Write-Host ("Session 2 output: {0}" -f ((Get-Content $out2 -ErrorAction SilentlyContinue) -join ' '))
}
elseif (-not $SkipClaude) {
    Write-Host 'Claude CLI not found on PATH; skipping session run. Start a session in the demo project manually.'
}

# --- Summary ---
Write-Host ''
Write-Host 'Tracked sessions:'
try {
    $sessions = Invoke-RestMethod -Uri "http://127.0.0.1:$Port/api/v1/sessions"
    foreach ($s in $sessions.sessions) {
        $shortId = if ($s.id.Length -ge 8) { $s.id.Substring(0, 8) } else { $s.id }
        Write-Host ("  {0,-10} {1,-16} {2}  {3}" -f $s.state, $s.project, $shortId, $s.title)
    }
}
catch { Write-Host '  (could not fetch sessions)' }

Write-Host ''
Write-Host "Dashboard on this PC:        http://127.0.0.1:$Port/"
if ($tsIp) { Write-Host "Dashboard on phone (Tailscale): http://${tsIp}:$Port/" }
else { Write-Host 'Tailscale address unavailable; dashboard is loopback-only.' }
Write-Host "Backend pid file:            $pidFile"
Write-Host "Stop backend with:           Stop-Process -Id (Get-Content `"$pidFile`")"
