#Requires -Version 7.0
<#
.SYNOPSIS
    Self-tests for repository security tooling (Conventional Commits + seeded secrets).

.DESCRIPTION
    Verifies that the commit message validator accepts valid Conventional
    Commits and rejects malformed ones, and that Gitleaks with the repository
    configuration detects synthetic secrets placed in an isolated temporary
    directory. Synthetic secrets are assembled at runtime and never committed.
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$failures = [System.Collections.Generic.List[string]]::new()

function Assert-True {
    param([bool]$Condition, [string]$Message)
    if ($Condition) { Write-Host "  PASS  $Message" -ForegroundColor Green }
    else { Write-Host "  FAIL  $Message" -ForegroundColor Red; $script:failures.Add($Message) }
}

$work = Join-Path $env:TEMP ("crc-tooling-test-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $work | Out-Null
try {
    Write-Host 'Conventional commit validator:'
    $validator = Join-Path $PSScriptRoot 'check-commit-msg.ps1'
    $cases = @(
        @{ Name = 'valid feature';         Text = 'feat(backend): add session registry'; Expected = 0 },
        @{ Name = 'valid docs no scope';   Text = 'docs: explain pairing flow';         Expected = 0 },
        @{ Name = 'valid breaking change'; Text = 'feat(api)!: replace event cursor';   Expected = 0 },
        @{ Name = 'valid merge commit';    Text = "Merge branch 'main'";                Expected = 0 },
        @{ Name = 'reject vague subject';  Text = 'update stuff';                       Expected = 1 },
        @{ Name = 'reject bare type';      Text = 'fix';                                Expected = 1 },
        @{ Name = 'reject uppercase type'; Text = 'Feat(backend): wrong case';          Expected = 1 },
        @{ Name = 'reject empty scope';    Text = 'feat(): missing scope';              Expected = 1 },
        @{ Name = 'reject overly long';    Text = 'feat(backend): ' + ('x' * 110);      Expected = 1 }
    )
    foreach ($case in $cases) {
        $file = Join-Path $work ('msg-' + [guid]::NewGuid().ToString('N') + '.txt')
        Set-Content -Path $file -Value $case.Text -Encoding utf8
        & pwsh -NoProfile -File $validator $file *> $null
        Assert-True -Condition ($LASTEXITCODE -eq $case.Expected) -Message $case.Name
    }

    Write-Host 'Gitleaks seeded secret detection:'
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
    if (-not $gitleaks) {
        Assert-True -Condition $false -Message 'gitleaks available (run scripts/install-gitleaks.ps1)'
    }
    else {
        $seedDir = Join-Path $work 'seeded'
        New-Item -ItemType Directory -Force -Path $seedDir | Out-Null
        $fakeToken = 'ghp_' + 'A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8'
        $fakeIp = '10.' + '20.30.40'
        $fakePath = 'C:\' + 'Users\alice\secret.txt'
        $fakeEmail = 'alice' + '@' + 'personal-domain.test'
        $fakeTailnet = 'laptop' + '.tail' + '1234.ts.' + 'net'
        @(
            "token = $fakeToken"
            "host = $fakeIp"
            "file = `"$(($fakePath -replace '\\', '\\'))`""
            "contact = $fakeEmail"
            "peer = $fakeTailnet"
        ) | Set-Content -Path (Join-Path $seedDir 'seeded.txt') -Encoding utf8

        $report = Join-Path $work 'report.json'
        & $gitleaks dir $seedDir -c (Join-Path $repoRoot '.gitleaks.toml') `
            --no-banner --redact --exit-code 0 -f json -r $report *> $null
        $found = @()
        if (Test-Path $report) {
            $found = @(Get-Content -Raw $report | ConvertFrom-Json | ForEach-Object { $_.RuleID })
        }
        Assert-True -Condition ($found -contains 'crc-private-ipv4') -Message 'custom rule detects private IPv4'
        Assert-True -Condition ($found -contains 'crc-windows-user-path') -Message 'custom rule detects Windows user path'
        Assert-True -Condition ($found -contains 'crc-personal-email') -Message 'custom rule detects personal email'
        Assert-True -Condition ($found -contains 'crc-tailnet-hostname') -Message 'custom rule detects Tailscale hostname'
        Assert-True -Condition (($found -contains 'github-pat') -or ($found.Count -ge 5)) -Message 'default Gitleaks rules detect synthetic token'

        $cleanDir = Join-Path $work 'clean'
        New-Item -ItemType Directory -Force -Path $cleanDir | Out-Null
        Set-Content -Path (Join-Path $cleanDir 'ok.txt') -Value 'no secrets here, see https://example.com' -Encoding utf8
        & $gitleaks dir $cleanDir -c (Join-Path $repoRoot '.gitleaks.toml') `
            --no-banner --redact --exit-code 1 *> $null
        Assert-True -Condition ($LASTEXITCODE -eq 0) -Message 'clean fixture yields no findings'
    }

    if ($failures.Count -gt 0) {
        Write-Host ''
        Write-Host "tooling tests: FAILED ($($failures.Count))" -ForegroundColor Red
        exit 1
    }
    Write-Host ''
    Write-Host 'tooling tests: OK'
    exit 0
}
finally {
    Remove-Item -Recurse -Force -Path $work -ErrorAction SilentlyContinue
}
