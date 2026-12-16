#Requires -Version 7.0
<#
.SYNOPSIS
    Enables repository-owned Git hooks and checks for local scanning tools.

.DESCRIPTION
    Sets repo-local core.hooksPath to .githooks so every clone gets the same
    pre-commit, commit-msg, and pre-push checks without relying on global Git
    configuration. Installs a checksum-verified Gitleaks binary if it is
    missing unless -SkipTools is given.

.PARAMETER SkipTools
    Do not attempt to install Gitleaks when it is missing.
#>
[CmdletBinding()]
param(
    [switch]$SkipTools
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot

Push-Location $repoRoot
try {
    if (-not (Test-Path -LiteralPath '.git')) {
        throw "Not a Git repository: $repoRoot"
    }
    foreach ($hook in @('pre-commit', 'commit-msg', 'pre-push')) {
        $path = Join-Path $repoRoot ".githooks/$hook"
        if (-not (Test-Path -LiteralPath $path)) { throw "Missing hook file: $path" }
    }

    & git config --local core.hooksPath .githooks
    if ($LASTEXITCODE -ne 0) { throw 'Failed to set core.hooksPath' }
    Write-Host 'Configured repo-local Git hooks: core.hooksPath=.githooks'

    $gitleaks = $null
    foreach ($candidate in @(
            (Join-Path $HOME '.local\bin\gitleaks.exe'),
            (Join-Path $HOME '.local\bin\gitleaks')
        )) {
        if (Test-Path -LiteralPath $candidate) { $gitleaks = $candidate; break }
    }
    if (-not $gitleaks) {
        $cmd = Get-Command gitleaks -ErrorAction SilentlyContinue
        if ($cmd) { $gitleaks = $cmd.Source }
    }

    if (-not $gitleaks -and -not $SkipTools) {
        Write-Host 'Gitleaks not found; installing pinned release...'
        & (Join-Path $PSScriptRoot 'install-gitleaks.ps1')
        if ($LASTEXITCODE -ne 0 -and $null -ne $LASTEXITCODE) { throw 'Gitleaks installation failed' }
        $gitleaks = Join-Path $HOME '.local\bin\gitleaks.exe'
    }
    if ($gitleaks -and (Test-Path -LiteralPath $gitleaks)) {
        Write-Host "Gitleaks: $gitleaks"
    }
    else {
        Write-Host 'Gitleaks is not installed. Hooks will block commits until you run scripts/install-gitleaks.ps1.' -ForegroundColor Yellow
    }

    Write-Host 'Hooks enabled: pre-commit (staged secret + privacy scan), commit-msg (Conventional Commits), pre-push (working tree + history scan).'
}
finally {
    Pop-Location
}
