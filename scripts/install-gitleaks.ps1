#Requires -Version 7.0
<#
.SYNOPSIS
    Installs a pinned, checksum-verified Gitleaks binary for local secret scanning.

.DESCRIPTION
    Downloads the official Gitleaks release for this Windows architecture,
    verifies its SHA-256 against the release checksums file, extracts it in an
    isolated temporary directory, and copies gitleaks.exe to the destination.
    No administrative privileges are required.

.PARAMETER Version
    Gitleaks release version without the leading "v" (default 8.30.1).

.PARAMETER Dest
    Target directory for gitleaks.exe (default %USERPROFILE%\.local\bin).
#>
[CmdletBinding()]
param(
    [string]$Version = '8.30.1',
    [string]$Dest = (Join-Path $HOME '.local\bin')
)

$ErrorActionPreference = 'Stop'

$arch = switch ($env:PROCESSOR_ARCHITECTURE) {
    'ARM64' { 'arm64' }
    'x86'   { 'x32' }
    default { 'x64' }
}
$asset = "gitleaks_${Version}_windows_${arch}.zip"
$baseUrl = "https://github.com/gitleaks/gitleaks/releases/download/v$Version"
$checksumsUrl = "$baseUrl/gitleaks_${Version}_checksums.txt"

$work = Join-Path $env:TEMP ("crc-gitleaks-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $work | Out-Null
try {
    Write-Host "Downloading Gitleaks v$Version checksums..."
    $checksumsPath = Join-Path $work 'checksums.txt'
    Invoke-WebRequest -Uri $checksumsUrl -OutFile $checksumsPath -UseBasicParsing

    $expected = $null
    foreach ($line in Get-Content $checksumsPath) {
        $parts = $line.Trim() -split '\s+', 2
        if ($parts.Count -eq 2 -and $parts[1].Trim() -eq $asset) {
            $expected = $parts[0].ToLowerInvariant()
            break
        }
    }
    if (-not $expected) { throw "No checksum entry found for $asset in release checksums" }

    $zipPath = Join-Path $work $asset
    Write-Host "Downloading $asset..."
    Invoke-WebRequest -Uri "$baseUrl/$asset" -OutFile $zipPath -UseBasicParsing
    $actual = (Get-FileHash -Path $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
        throw "SHA-256 mismatch for $asset`: expected $expected, got $actual"
    }
    Write-Host "Checksum verified: $actual"

    $extractDir = Join-Path $work 'extract'
    Expand-Archive -Path $zipPath -DestinationPath $extractDir -Force
    $exe = Join-Path $extractDir 'gitleaks.exe'
    if (-not (Test-Path $exe)) { throw "gitleaks.exe not found inside $asset" }

    New-Item -ItemType Directory -Force -Path $Dest | Out-Null
    $target = Join-Path $Dest 'gitleaks.exe'
    Copy-Item -Path $exe -Destination $target -Force
    Write-Host "Installed: $target"
    & $target version
}
finally {
    Remove-Item -Recurse -Force -Path $work -ErrorAction SilentlyContinue
}
