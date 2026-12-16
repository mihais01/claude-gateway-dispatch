#Requires -Version 7.0
<#
.SYNOPSIS
    Repository privacy and secret checks.

.DESCRIPTION
    Runs Gitleaks (default rules + repository rules from .gitleaks.toml) and a
    local-environment privacy scan that checks repository files for values from
    this machine (profile path, user name, computer name, personal Git email,
    local and Tailscale IP addresses, Tailscale hostname) without storing those
    values in the repository. Matched values are never printed.

.PARAMETER Staged
    Check staged changes only (used by the pre-commit hook).

.PARAMETER All
    Check the working tree (tracked + untracked non-ignored files).

.PARAMETER History
    Check all commits and commit author/committer identities.

.PARAMETER GitleaksPath
    Optional explicit path to the gitleaks executable.

.EXAMPLE
    pwsh -File scripts/security-check.ps1 -Staged
    pwsh -File scripts/security-check.ps1 -All -History
#>
[CmdletBinding()]
param(
    [switch]$Staged,
    [switch]$History,
    [switch]$All,
    [string]$GitleaksPath
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$issues = [System.Collections.Generic.List[string]]::new()

if (-not ($Staged -or $History -or $All)) { $All = $true }

function Find-Gitleaks {
    param([string]$Explicit)
    if ($Explicit -and (Test-Path -LiteralPath $Explicit)) { return (Resolve-Path -LiteralPath $Explicit).Path }
    foreach ($candidate in @(
            (Join-Path $HOME '.local\bin\gitleaks.exe'),
            (Join-Path $HOME '.local\bin\gitleaks'),
            (Join-Path $env:LOCALAPPDATA 'Microsoft\WinGet\Links\gitleaks.exe')
        )) {
        if (Test-Path -LiteralPath $candidate) { return $candidate }
    }
    $cmd = Get-Command gitleaks -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    return $null
}

function Add-Pattern {
    param(
        [System.Collections.Generic.List[object]]$List,
        [string]$Name,
        [string]$Value,
        [switch]$IgnoreCase,
        [switch]$WordBoundaries
    )
    if ([string]::IsNullOrWhiteSpace($Value) -or $Value.Length -lt 3) { return }
    $escaped = [regex]::Escape($Value)
    if ($WordBoundaries) { $escaped = "(?<![A-Za-z0-9])$escaped(?![A-Za-z0-9])" }
    $options = if ($IgnoreCase) {
        [System.Text.RegularExpressions.RegexOptions]::IgnoreCase
    } else {
        [System.Text.RegularExpressions.RegexOptions]::None
    }
    $List.Add([pscustomobject]@{ Name = $Name; Regex = [regex]::new($escaped, $options) })
}

function Add-PathPattern {
    param(
        [System.Collections.Generic.List[object]]$List,
        [string]$Name,
        [string]$PathValue
    )
    if ([string]::IsNullOrWhiteSpace($PathValue)) { return }
    $segments = $PathValue.Trim() -split '[\\/]+' | Where-Object { $_ -ne '' }
    if ($segments.Count -lt 2) { return }
    $escaped = ($segments | ForEach-Object { [regex]::Escape($_) }) -join '[\\/]+'
    $List.Add([pscustomobject]@{
            Name  = $Name
            Regex = [regex]::new($escaped, [System.Text.RegularExpressions.RegexOptions]::IgnoreCase)
        })
}

function Get-LocalPatterns {
    $patterns = [System.Collections.Generic.List[object]]::new()

    # Profile directory matches both single and JSON-escaped separators.
    Add-PathPattern -List $patterns -Name 'local-profile-path' -PathValue $env:USERPROFILE
    Add-Pattern -List $patterns -Name 'local-username' -Value $env:USERNAME -WordBoundaries
    Add-Pattern -List $patterns -Name 'local-computer-name' -Value $env:COMPUTERNAME -IgnoreCase -WordBoundaries

    $emails = @()
    foreach ($scope in @('--global', '--local')) {
        try {
            $emails += @(& git config $scope --get-all user.email 2>$null)
        }
        catch { }
    }
    $emails += @($env:GIT_AUTHOR_EMAIL, $env:GIT_COMMITTER_EMAIL)
    foreach ($email in ($emails | Where-Object { $_ } | Sort-Object -Unique)) {
        if ($email -match '(?i)(?:users\.noreply\.github\.com|noreply@github\.com|@example\.(?:com|org|net|invalid)$)') { continue }
        Add-Pattern -List $patterns -Name 'local-git-email' -Value $email -IgnoreCase
    }

    $ips = [System.Collections.Generic.List[string]]::new()
    try {
        $cmd = Get-Command tailscale -ErrorAction SilentlyContinue
        if ($cmd) {
            $raw = & $cmd.Source status --json 2>$null | Out-String
            if ($raw) {
                $status = $raw | ConvertFrom-Json
                if ($status.Self) {
                    foreach ($ip in @($status.Self.TailscaleIPs)) { if ($ip) { $ips.Add([string]$ip) } }
                    if ($status.Self.DNSName) {
                        $dns = ([string]$status.Self.DNSName).TrimEnd('.')
                        Add-Pattern -List $patterns -Name 'local-tailscale-hostname' -Value $dns -IgnoreCase
                    }
                }
            }
        }
    }
    catch { }
    try {
        foreach ($addr in @(Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | Select-Object -ExpandProperty IPAddress)) {
            if ($addr) { $ips.Add([string]$addr) }
        }
    }
    catch { }
    foreach ($ip in ($ips | Where-Object {
                $_ -and $_ -notmatch '^(127\.|0\.0\.0\.0$|169\.254\.|255\.255\.255\.255$)' -and $_ -notmatch '^192\.168\.1\.50$'
            } | Sort-Object -Unique)) {
        Add-Pattern -List $patterns -Name 'local-ip-address' -Value $ip -WordBoundaries
    }
    return $patterns
}

function Get-TargetFiles {
    if ($Staged) {
        $names = @(& git -c core.quotepath=false diff --cached --name-only --diff-filter=ACMR 2>$null)
    }
    else {
        $names = @(& git -c core.quotepath=false ls-files --cached --others --exclude-standard 2>$null)
    }
    return ($names | Where-Object { $_ } | Sort-Object -Unique)
}

function Test-TextFile {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $false }
    $info = Get-Item -LiteralPath $Path
    if ($info.Length -gt 5MB) { return $false }
    $stream = [System.IO.File]::OpenRead($info.FullName)
    try {
        $buffer = New-Object byte[] 8192
        $read = $stream.Read($buffer, 0, $buffer.Length)
        for ($i = 0; $i -lt $read; $i++) { if ($buffer[$i] -eq 0) { return $false } }
    }
    finally { $stream.Dispose() }
    return $true
}

function Invoke-LocalPrivacyScan {
    $patterns = @(Get-LocalPatterns)
    $files = @(Get-TargetFiles)
    $findings = [System.Collections.Generic.List[string]]::new()
    foreach ($file in $files) {
        if ($file -match '^(target|\.git|mobile/build)/') { continue }
        if (-not (Test-TextFile -Path $file)) { continue }
        $reported = @{}
        $lineNo = 0
        foreach ($line in [System.IO.File]::ReadLines((Join-Path $repoRoot $file))) {
            $lineNo++
            foreach ($pattern in $patterns) {
                if ($reported.ContainsKey($pattern.Name)) { continue }
                if ($pattern.Regex.IsMatch($line)) {
                    $reported[$pattern.Name] = $true
                    $findings.Add("$($pattern.Name): $file`:$lineNo")
                }
            }
        }
    }
    return $findings
}

function Test-HistoryIdentities {
    $findings = [System.Collections.Generic.List[string]]::new()
    $emails = @(& git log --format='%ae%n%ce' 2>$null | Where-Object { $_ } | Sort-Object -Unique)
    foreach ($email in $emails) {
        if ($email -match '(?i)(?:users\.noreply\.github\.com|noreply@github\.com|@example\.(?:com|org|net|invalid)$)') { continue }
        $findings.Add('git-history-identity: commit author/committer email is not a GitHub noreply or example address')
    }
    return $findings
}

Push-Location $repoRoot
try {
    $gitleaks = Find-Gitleaks -Explicit $GitleaksPath
    if (-not $gitleaks) {
        $issues.Add('gitleaks-not-found: run scripts/install-gitleaks.ps1 or scripts/install-git-hooks.ps1')
    }
    else {
        $globalArgs = @('--no-banner', '--redact', '--exit-code', '1', '-c', (Join-Path $repoRoot '.gitleaks.toml'))
        if ($Staged) {
            Write-Host 'secret-scan: gitleaks staged changes'
            & $gitleaks git --staged @globalArgs . | Out-Host
            if ($LASTEXITCODE -ne 0) { $issues.Add('gitleaks: potential secret in staged changes') }
        }
        if ($All) {
            Write-Host 'secret-scan: gitleaks working tree (publishable files only)'
            # Export tracked + untracked non-ignored files to a clean temporary tree so
            # ignored local artifacts (build output, key.properties, local.properties,
            # .dart_tool, databases) are never scanned as if they were publishable.
            $scanRoot = Join-Path $env:TEMP ("crc-gitleaks-tree-" + [guid]::NewGuid().ToString('N'))
            New-Item -ItemType Directory -Force -Path $scanRoot | Out-Null
            try {
                foreach ($file in @(Get-TargetFiles)) {
                    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { continue }
                    $dest = Join-Path $scanRoot $file
                    $parent = Split-Path -Parent $dest
                    if ($parent) { New-Item -ItemType Directory -Force -Path $parent | Out-Null }
                    Copy-Item -LiteralPath $file -Destination $dest -Force
                }
                & $gitleaks dir $scanRoot @globalArgs | Out-Host
                if ($LASTEXITCODE -ne 0) { $issues.Add('gitleaks: potential secret in working tree') }
            }
            finally {
                Remove-Item -Recurse -Force -Path $scanRoot -ErrorAction SilentlyContinue
            }
        }
        if ($History) {
            Write-Host 'secret-scan: gitleaks git history'
            & $gitleaks git . @globalArgs | Out-Host
            if ($LASTEXITCODE -ne 0) { $issues.Add('gitleaks: potential secret in git history') }
        }
    }

    if ($Staged -or $All) {
        $checked = @(Get-TargetFiles).Count
        Write-Host "privacy-scan: local environment patterns over $checked file(s)"
        foreach ($finding in @(Invoke-LocalPrivacyScan)) { $issues.Add($finding) }
    }
    if ($History) {
        Write-Host 'privacy-scan: commit identities'
        foreach ($finding in @(Test-HistoryIdentities)) { $issues.Add($finding) }
    }

    if ($issues.Count -gt 0) {
        Write-Host ''
        Write-Host 'security-check: FAILED' -ForegroundColor Red
        foreach ($issue in $issues) { Write-Host "  - $issue" -ForegroundColor Red }
        Write-Host 'Matched values are intentionally not printed. Inspect the file or commit locally.'
        exit 1
    }
    Write-Host 'security-check: OK'
    exit 0
}
finally {
    Pop-Location
}
