# Windows x64 preview packaging

Run this recipe on a Windows 10 version 2004 or later or Windows 11 x64 development machine. It produces a portable ZIP and, on request, an unsigned MSIX. Signing, installation and runtime checks are separate manual steps.

## Build and package

Use Rust 1.94.0 with the `x86_64-pc-windows-msvc` target, Visual Studio C++ Build Tools with an x64 linker and Windows SDK, PowerShell 7.2 or later, and Python 3.9 or later on PATH. Open PowerShell 7 from a Developer PowerShell or Native Tools session so the Microsoft build tools are visible. Run from the source checkout. Fetch the full locked dependency graph from the configured registry so the offline packager can resolve license metadata.

```powershell
rustup toolchain install 1.94.0 --profile minimal
rustup target add --toolchain 1.94.0 x86_64-pc-windows-msvc
cargo fetch --locked
.\packaging\windows\package.ps1
```

The script builds with `--release --locked --offline`. It writes `dist\windows\Syntragram-0.1.0-windows-x64.zip` and its SHA-256 sidecar. Pass `-OutputDirectory` to choose a different output directory. The ZIP has one root folder with the executable, run guides, build metadata and notices. Member order and timestamps are fixed for identical inputs. A different native build, SDK or compression library can change the output bytes.

Extract the portable ZIP and run `syntragram.exe` to open the offline demo. Windows may need the Microsoft Visual C++ runtime required by your build. Use `dumpbin /headers /dependents .\syntragram.exe` from a Developer PowerShell to inspect the architecture and imported libraries. Get any missing runtime from Microsoft. TDLib and Telegram credentials are supplied separately through the Connect setup.

## Manual Windows CI gate

The workflow in `.github/workflows/windows-portable.yml` uses the `windows-2022` runner with Visual Studio C++ tools and the Windows SDK. It is dispatched manually after the workflow is available on the repository's default branch. Select the revision to test. The job confirms the checkout SHA, builds the locked MSVC release with the portable recipe, and compares the ZIP checksum and embedded executable hash before running the extracted app. It publishes the ZIP, checksum, and validation report only after the smoke passes.

The report lists the PE imports and checks that the runner's System32 supplies the direct DLLs. Windows resolves its API-set contracts during startup. The extracted app runs from a separate working directory with fresh local app data, a system-only search path, and the Syntragram launcher variables removed. The smoke waits up to 30 seconds for the offline Slint window and then requests normal closure. The app must exit successfully within 10 seconds. A runner without an interactive desktop fails the check. The job covers the baseline portable demo. MSIX registration, Windows 11 toasts, OBS capture, optional audio DLLs and live Telegram have separate checks.

To run the same smoke on an interactive Windows machine after an authorized build, pass the checkout SHA to both scripts:

```powershell
$sourceSha = (git rev-parse HEAD).Trim()
.\packaging\windows\package.ps1 -SourceSha $sourceSha
.\packaging\windows\smoke-portable.ps1 -ZipPath '.\dist\windows\Syntragram-0.1.0-windows-x64.zip' -SourceSha $sourceSha
```

## Provision TDLib separately

For the Windows portable ZIP, build a trusted x64 `tdjson.dll` from upstream TDLib 1.8.72 at revision `54c71aa51458b0e4ab6cab2fda1fb61a35ccf607` with the [upstream build instructions](https://tdlib.github.io/td/build.html). Keep any matching runtime DLL dependencies beside `tdjson.dll`. In **Connect**, enter its full path or set `SYNTRAGRAM_TDJSON` in your local launcher. **Check runtime** verifies the JSON interface and version locally. Use your own API credentials through local setup for any future authorized login. [TDLib source and preflight details](TDLIB_PREFLIGHT.md)

## Optional portable audio playback

For the extracted x64 portable build, put the trusted x64 `SDL2.dll` and `sndfile.dll` beside `syntragram.exe`. Use an SDL 2.x Windows runtime and libsndfile 1.2 or later built with Ogg/Opus encoding and decoding, plus MPEG decoding for MP3 playback. The upstream CMake options are `ENABLE_EXTERNAL_LIBS` and `ENABLE_MPEG`. Keep any codec DLL dependencies from the same runtime distribution in that directory and preserve their notices. Use a directory you control. [SDL releases](https://github.com/libsdl-org/SDL/releases) · [libsndfile releases](https://github.com/libsndfile/libsndfile/releases) · [libsndfile build options](https://github.com/libsndfile/libsndfile/blob/1.2.2/CMakeLists.txt)

Playback and recording load those DLLs only when requested. The Windows loader resolves their dependencies from the executable directory and System32. Syntragram's ZIP and default MSIX omit optional audio DLLs. The default MSIX still supports exporting audio for a local player.

For a Windows runtime smoke test, use the [synthetic TDLib fixture](tests/fixtures/README.md#windows-portable-audio-smoke) to save and play an Ogg/Opus voice note and an MP3 track. Check Pause, Resume, Stop, elapsed time, and stopping on a chat switch or Streamer activation. After closing the portable app, temporarily move one audio DLL out of the application directory and repeat. Saving should still work and Play should report that the audio setup is incomplete. Restore the DLL before the next check.

In a focused Live chat or topic that permits voice notes, use **Record voice note**, **Stop for review**, and **Discard recording** or **Send voice note**. The app opens the default input only after the first button, records for at most 60 seconds, and requires explicit confirmation before sending. Check Windows microphone access for desktop apps if opening the input fails. Test that changing chats, losing focus, or enabling Streamer mode discards unsent audio. If a DLL or encoding capability is missing, recording reports an error and leaves the composer intact. Hardware and runtime behavior on Windows still require a Windows smoke test.

## Optional managed video player

Place trusted x64 `ffplay.exe` and `ffprobe.exe` beside `syntragram.exe`, or set the launcher’s `SYNTRAGRAM_FFPLAY` and `SYNTRAGRAM_FFPROBE` to their absolute local executable paths. Keep the build and its DLL dependencies together in a directory you control. The portable ZIP omits FFmpeg tools. Syntragram rejects relative, network, script, and reparse-point executables on Windows. It starts the trusted executable directly with a bounded private file copy and fixed arguments. FFplay’s separate window is outside Syntragram’s capture exclusion. Turn on Streamer mode before sharing to prevent new playback and close any managed player.

Save a supported video, keep its message selected, then choose **Open Saved Video**. Check that opening needs an explicit action, **Stop video** closes the window, and leaving the conversation, disconnecting, or enabling Streamer mode stops playback. A missing or invalid executable reports an error and leaves the saved export available. RC7’s Windows executable resolution and playback code have target checks. The actual Windows FFplay window and its capture behavior still need runtime verification.

## Optional registered MSIX for Windows toasts

Choose a signing certificate first. Set `$publisher` to its exact Subject distinguished name. Set `$sdkTools` to the actual `x64` tools directory of the installed Windows SDK. Use a fresh output directory if a portable ZIP already exists. The package version is independent of the Cargo app version. Keep the publisher and identity stable and raise the package version for an upgrade.

```powershell
$msixArgs = @{
    Msix = $true
    Publisher = $publisher
    MakeAppxPath = (Join-Path $sdkTools 'MakeAppx.exe')
    PackageVersion = '1.0.0.0'
    OutputDirectory = '.\dist\windows-msix'
}
.\packaging\windows\package.ps1 @msixArgs
```

This produces the portable ZIP and `Syntragram-1.0.0.0-windows-x64.unsigned.msix` with separate checksums. The manifest registers package name `SyntraChat.Syntragram` and application ID `Syntragram` with full-trust execution. Windows assembles the AUMID from the package family name and application ID. The toast backend uses the process AUMID. The manifest omits click activation.

Use an authorized certificate in your Windows certificate store, trusted according to the installation environment's policy. Set `$thumbprint` to the selected certificate’s thumbprint. Sign a separate copy and verify it before installing it for the current user. Signing changes the package bytes, so compute a separate checksum for that copy if needed.

```powershell
$unsigned = '.\dist\windows-msix\Syntragram-1.0.0.0-windows-x64.unsigned.msix'
$signed = '.\dist\windows-msix\Syntragram-1.0.0.0-windows-x64.msix'
if (Test-Path -LiteralPath $signed) { throw 'Choose a fresh signed output path.' }
Copy-Item -LiteralPath $unsigned -Destination $signed
& (Join-Path $sdkTools 'SignTool.exe') sign /fd SHA256 /sha1 $thumbprint $signed
if ($LASTEXITCODE -ne 0) { throw 'MSIX signing failed.' }
& (Join-Path $sdkTools 'SignTool.exe') verify /pa /v $signed
if ($LASTEXITCODE -ne 0) { throw 'MSIX signature verification failed.' }
Add-AppxPackage -Path $signed
```

The package publisher must match the signing certificate. Launch **Syntragram** from Start for registered identity. The packaging script neither signs nor installs packages or certificates. Keep signing keys, PFX files and credentials outside the checkout and output directories. [Windows notification setup](WINDOWS_NOTIFICATIONS.md)

## Manual smoke checks

1. Verify the ZIP or unsigned MSIX checksum with `Get-FileHash -Algorithm SHA256`. Start the portable executable and send a local sample message in the offline demo. Open **About** to check the Slint attribution. **Theme → Desktop notifications** should report the MSIX identity requirement.
2. Close the portable app and run `& .\syntragram.exe --test-dc`. Check **TEST SERVER** in the title. The demo remains offline. Configuration is under the current user’s local app-data directory, with different production and test-mode namespaces. Windows may virtualize those paths for the registered package.
3. After signing and installing, launch the package from Start. Use only the [synthetic TDLib fixture](tests/fixtures/README.md) to verify opt-in, focus, mute, preview and Streamer behavior. [Notification checklist](WINDOWS_NOTIFICATIONS.md)
4. Verify full-window exclusion and restoring normal capture using the offline demo. [OBS checklist](STREAMER_MODE.md)

Run the package helper and manifest layout tests with synthetic input using `python3 -B -m unittest discover -s packaging/windows -p test_package.py` from the source checkout. The current private revision still needs a Windows run of the manual portable gate. MakeAppx, signing, installation, toast delivery, and capture need their own Windows verification.
