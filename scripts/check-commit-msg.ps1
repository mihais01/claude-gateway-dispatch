#Requires -Version 7.0
<#
.SYNOPSIS
    Validates a commit message against Conventional Commits.

.DESCRIPTION
    Used by the commit-msg hook and CI. Accepts Conventional Commits headers
    such as "feat(backend): add session store" and rejects vague or malformed
    subjects. Merge commits are allowed.

.PARAMETER MessageFile
    Path to the commit message file (as passed by Git's commit-msg hook).
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory, Position = 0)]
    [string]$MessageFile
)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path -LiteralPath $MessageFile)) {
    Write-Error "Commit message file not found: $MessageFile"
    exit 1
}

$lines = Get-Content -LiteralPath $MessageFile -Encoding UTF8 |
    Where-Object { $_ -notmatch '^\s*#' }
$subject = $lines | Where-Object { $_.Trim() -ne '' } | Select-Object -First 1

if (-not $subject) {
    Write-Host 'commit-msg: empty commit message' -ForegroundColor Red
    exit 1
}

$subject = $subject.Trim()

if ($subject -match '^(Merge |Revert ")') {
    exit 0
}

$pattern = '^(feat|fix|docs|refactor|perf|test|build|ci|chore|revert)(\([a-z0-9][a-z0-9-]*\))?!?: \S.*$'

if ($subject.Length -gt 100) {
    Write-Host "commit-msg: subject is $($subject.Length) characters; keep it at most 100" -ForegroundColor Red
    exit 1
}
if ($subject -cnotmatch $pattern) {
    Write-Host 'commit-msg: invalid Conventional Commits subject' -ForegroundColor Red
    Write-Host '  expected: <type>(<scope>): <description>'
    Write-Host '  types:    feat fix docs refactor perf test build ci chore revert'
    Write-Host '  example:  feat(backend): add session registry'
    exit 1
}
exit 0
