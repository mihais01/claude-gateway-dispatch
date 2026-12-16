#Requires -Version 7.0
<#
.SYNOPSIS
    Creates a local Android release signing keystore outside the repository.

.DESCRIPTION
    Generates a release keystore under %LOCALAPPDATA%\claude-remote-control\android-signing
    and writes mobile/android/key.properties (gitignored) pointing to it.
    The random passwords are never printed and never written inside the repository.
    Keep the keystore and passwords backed up: Android only accepts APK updates
    signed with the same certificate.
#>
[CmdletBinding()]
param(
    [string]$StorePath = (Join-Path $env:LOCALAPPDATA 'claude-remote-control\android-signing\crc-release.jks'),
    [string]$Alias = 'crc-release'
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$keyProperties = Join-Path $root 'mobile\android\key.properties'

if ((Test-Path $StorePath) -or (Test-Path $keyProperties)) {
    Write-Host "Signing material already exists:"
    if (Test-Path $StorePath) { Write-Host "  keystore: $StorePath" }
    if (Test-Path $keyProperties) { Write-Host "  properties: $keyProperties" }
    Write-Host 'Refusing to overwrite existing signing credentials. Move them aside manually if you intend to rotate.'
    exit 1
}

$keytool = $null
foreach ($candidate in @(
        (Get-Command keytool -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue),
        (Join-Path $env:JAVA_HOME 'bin\keytool.exe')
    )) {
    if ($candidate -and (Test-Path $candidate)) { $keytool = $candidate; break }
}
if (-not $keytool) { throw 'keytool not found. Install a JDK or Android Studio and ensure JAVA_HOME/keytool are available.' }

New-Item -ItemType Directory -Force -Path (Split-Path -Parent $StorePath) | Out-Null
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $keyProperties) | Out-Null

$bytes = [byte[]]::new(24)
[System.Security.Cryptography.RandomNumberGenerator]::Fill($bytes)
$password = [Convert]::ToBase64String($bytes).Replace('+', 'A').Replace('/', 'B').Replace('=', 'C')

& $keytool -genkeypair -noprompt -keystore $StorePath -alias $Alias `
    -keyalg RSA -keysize 3072 -validity 10000 `
    -storepass $password -keypass $password `
    -dname 'CN=Claude Remote Control, OU=Mobile, O=Claude Remote Control Contributors, L=Local, ST=Local, C=US' | Out-Host
if ($LASTEXITCODE -ne 0) { throw 'keytool failed to generate the keystore' }

$storeForProperties = $StorePath -replace '\\', '/'
@(
    "storeFile=$storeForProperties"
    "storePassword=$password"
    "keyAlias=$Alias"
    "keyPassword=$password"
) | Set-Content -Path $keyProperties -Encoding utf8

Write-Host ''
Write-Host "Keystore created: $StorePath"
Write-Host "Properties written: $keyProperties (gitignored)"
Write-Host 'Back up both files. Losing this keystore prevents signing updates for existing installs.'
