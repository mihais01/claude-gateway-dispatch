#Requires -Version 7.0
<#
.SYNOPSIS
    Analyzes, tests, and builds the Flutter Android APK.

.PARAMETER DebugBuild
    Build a debug APK instead of release.

.PARAMETER SkipTests
    Skip flutter analyze and flutter test.

.PARAMETER Install
    Install the resulting APK with adb when an authorized device is connected.
#>
[CmdletBinding()]
param(
    [switch]$DebugBuild,
    [switch]$SkipTests,
    [switch]$Install
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$mobile = Join-Path $root 'mobile'

if (-not $env:ANDROID_HOME) {
    $defaultSdk = Join-Path $env:LOCALAPPDATA 'Android\Sdk'
    if (Test-Path $defaultSdk) { $env:ANDROID_HOME = $defaultSdk }
}

Push-Location $mobile
try {
    & flutter pub get
    if ($LASTEXITCODE -ne 0) { throw 'flutter pub get failed' }
    if (-not $SkipTests) {
        & flutter analyze
        if ($LASTEXITCODE -ne 0) { throw 'flutter analyze failed' }
        & flutter test
        if ($LASTEXITCODE -ne 0) { throw 'flutter test failed' }
    }
    if ($DebugBuild) {
        & flutter build apk --debug
    } else {
        if (-not (Test-Path (Join-Path $mobile 'android\key.properties')) -and -not $env:CRC_ANDROID_KEYSTORE) {
            Write-Host 'Warning: no release signing configuration found; Flutter will fall back to debug signing.' -ForegroundColor Yellow
            Write-Host 'Run scripts/setup-android-signing.ps1 to create a local release keystore.' -ForegroundColor Yellow
        }
        & flutter build apk --release
    }
    if ($LASTEXITCODE -ne 0) { throw 'flutter build apk failed' }

    $apk = Join-Path $mobile ('build\app\outputs\flutter-apk\' + ($(if ($DebugBuild) { 'app-debug.apk' } else { 'app-release.apk' })))
    $hash = (Get-FileHash -Path $apk -Algorithm SHA256).Hash
    Write-Host ''
    Write-Host "APK:    $apk"
    Write-Host "SHA256: $hash"

    if ($Install) {
        $adb = Join-Path $env:ANDROID_HOME 'platform-tools\adb.exe'
        if (-not (Test-Path $adb)) { $adb = (Get-Command adb -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source) }
        if (-not $adb) { throw 'adb not found' }
        $devices = & $adb devices | Select-String -Pattern '\tdevice$'
        if (-not $devices) { throw 'No authorized Android device connected via adb' }
        & $adb install -r $apk
        if ($LASTEXITCODE -ne 0) { throw 'adb install failed' }
        Write-Host 'APK installed.'
    }
}
finally {
    Pop-Location
}
