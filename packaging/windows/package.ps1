#Requires -Version 7.2
[CmdletBinding(DefaultParameterSetName = 'Portable')]
param(
    [string] $OutputDirectory,
    [ValidatePattern('\A[0-9a-f]{40}\z')]
    [string] $SourceSha,
    [Parameter(Mandatory, ParameterSetName = 'Msix')]
    [switch] $Msix,
    [Parameter(Mandatory, ParameterSetName = 'Msix')]
    [string] $Publisher,
    [Parameter(ParameterSetName = 'Msix')]
    [string] $PackageVersion = '1.0.0.0',
    [Parameter(Mandatory, ParameterSetName = 'Msix')]
    [string] $MakeAppxPath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw 'Run this script on Windows x64 from a Developer PowerShell session.'
}

$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
if ([string]::IsNullOrWhiteSpace($OutputDirectory)) {
    $OutputDirectory = Join-Path $root 'dist\windows'
}
$outputPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
$python = (Get-Command python.exe -CommandType Application | Select-Object -First 1).Source
$rustup = (Get-Command rustup.exe -CommandType Application | Select-Object -First 1).Source
$packageArgs = @((Join-Path $PSScriptRoot 'package.py'), '--output-dir', $outputPath)
if ($SourceSha) {
    $packageArgs += "--source-sha=$SourceSha"
}
if ($Msix) {
    $sdkTool = Get-Item -LiteralPath $MakeAppxPath
    if ($sdkTool.PSIsContainer -or $sdkTool.Name -ne 'MakeAppx.exe') {
        throw 'Supply the full path to MakeAppx.exe from your installed Windows SDK.'
    }
    $packageArgs += @("--makeappx=$($sdkTool.FullName)", "--publisher=$Publisher", "--package-version=$PackageVersion")
}

$oldStrip = $env:CARGO_PROFILE_RELEASE_STRIP
Push-Location -LiteralPath $root
try {
    $env:CARGO_PROFILE_RELEASE_STRIP = 'symbols'
    & $rustup run 1.94.0 cargo build --release --target x86_64-pc-windows-msvc --locked --offline
    if ($LASTEXITCODE -ne 0) {
        throw "Locked Windows build failed (exit $LASTEXITCODE)."
    }
    & $rustup run 1.94.0 $python @packageArgs
    if ($LASTEXITCODE -ne 0) {
        throw "Packaging failed (exit $LASTEXITCODE)."
    }
}
finally {
    $env:CARGO_PROFILE_RELEASE_STRIP = $oldStrip
    Pop-Location
}
