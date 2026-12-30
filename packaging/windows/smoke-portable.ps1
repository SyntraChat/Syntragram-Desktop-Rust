#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string] $ZipPath,
    [Parameter(Mandatory)]
    [ValidatePattern('\A[0-9a-f]{40}\z')]
    [string] $SourceSha
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or [System.Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
    throw 'Run this smoke test from x64 PowerShell on Windows.'
}

$zip = Get-Item -LiteralPath $ZipPath
$hash = (Get-FileHash -LiteralPath $zip.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
$checksum = (Get-Content -LiteralPath "$($zip.FullName).sha256" -Raw).TrimEnd()
if ($checksum -cne "$hash  $($zip.Name)") { throw 'The portable ZIP checksum did not match.' }

$scratch = (New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) "syntragram-smoke-$([Guid]::NewGuid())")).FullName
$process = $null
try {
    $extracted = Join-Path $scratch 'extract'
    Expand-Archive -LiteralPath $zip.FullName -DestinationPath $extracted
    $bundle = Join-Path $extracted $zip.BaseName
    $exe = Join-Path $bundle 'syntragram.exe'
    $info = Get-Content -LiteralPath (Join-Path $bundle 'BUILD-INFO.txt')
    $exeHash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($info -cnotcontains "Source revision: $SourceSha" -or
        $info -cnotcontains "Executable SHA-256: $exeHash") {
        throw 'The extracted executable hash or source revision did not match BUILD-INFO.txt.'
    }
    if (Get-ChildItem -LiteralPath $bundle -Recurse -File -Filter '*.dll') {
        throw 'The portable smoke expects a ZIP without optional DLLs.'
    }

    $dumpbin = (Get-Command dumpbin.exe -CommandType Application).Source
    $dependencies = & $dumpbin /NOLOGO /DEPENDENTS $exe
    if ($LASTEXITCODE -ne 0) { throw 'dumpbin could not inspect the extracted executable.' }
    $names = @(
        $dependencies | ForEach-Object {
            if ($_ -match '^\s+([A-Za-z0-9_.-]+\.dll)\s*$') { $Matches[1] }
        } | Sort-Object -Unique
    )
    if ($names.Count -eq 0) { throw 'The PE import report contained no DLL names.' }
    $system = [Environment]::SystemDirectory
    foreach ($name in $names) {
        # API-set contracts are virtual. The native launch checks resolution on this runner.
        if ($name -notmatch '^(api|ext)-ms-' -and -not (Test-Path -LiteralPath (Join-Path $system $name) -PathType Leaf)) {
            throw "Required DLL is missing from System32: $name."
        }
    }

    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.UseShellExecute = $false
    $start.WorkingDirectory = (New-Item -ItemType Directory -Path (Join-Path $scratch 'cwd')).FullName
    foreach ($name in @($start.Environment.Keys)) {
        if ($name -like 'SYNTRAGRAM_*') { [void] $start.Environment.Remove($name) }
    }
    $start.Environment['Path'] = "$system;$env:SystemRoot"
    $start.Environment['LOCALAPPDATA'] = (New-Item -ItemType Directory -Path (Join-Path $scratch 'profile')).FullName
    $start.Environment['SLINT_BACKEND'] = 'winit-software'
    $process = [Diagnostics.Process]::Start($start)
    $startup = [Diagnostics.Stopwatch]::StartNew()
    do {
        $process.Refresh()
        if ($process.HasExited) { throw "Syntragram exited before showing a window (exit $($process.ExitCode))." }
        if ($process.MainWindowHandle -ne [IntPtr]::Zero -and $process.MainWindowTitle -ceq 'Syntragram') { break }
        Start-Sleep -Milliseconds 200
    } while ($startup.Elapsed.TotalSeconds -lt 30)
    if ($process.MainWindowHandle -eq [IntPtr]::Zero -or $process.MainWindowTitle -cne 'Syntragram') {
        throw 'The offline Syntragram window did not appear within 30 seconds. An interactive runner desktop is required.'
    }
    if (-not $process.CloseMainWindow()) { throw 'Windows could not send a normal close request.' }
    if (-not $process.WaitForExit(10000)) { throw 'The offline demo did not exit within 10 seconds of closing.' }
    if ($process.ExitCode -ne 0) { throw "The offline demo returned exit code $($process.ExitCode)." }

    "Source revision: $SourceSha"
    "ZIP SHA-256: $hash"
    "Executable SHA-256: $exeHash"
    "Windows version: $([Environment]::OSVersion.Version)"
    "Imported DLLs: $($names -join ', ')"
    $dependencies
    'The extracted native Slint demo opened its window and exited normally (exit 0).'
}
finally {
    if ($null -ne $process) {
        if (-not $process.HasExited) {
            $process.Kill()
            [void] $process.WaitForExit(5000)
        }
        $process.Dispose()
    }
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
