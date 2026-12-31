# Syntragram Linux preview

The x86-64 TDLib kit contains the Syntragram executable, the exact verified official TDLib 1.8.72 library, and their notices. Extract it with a normal private or read-only-to-others directory mode, such as under umask `022` or `077`, and keep the directory together. The kit uses your system's graphical desktop and libraries.

## Run the offline demo

From the extracted directory, run:

```sh
./syntragram
```

The default workspace is an offline demo with synthetic conversations. **Send locally** stays in the demo. **About** displays the Slint attribution. You can also run the executable by absolute path from another directory.

## System dependencies

Check `BUILD-INFO.txt` for the ELF requirements and hashes of both binaries. On CachyOS or Arch Linux, the core system runtimes are glibc, Fontconfig, a system font, the GCC unwinder and C++ runtime, OpenSSL 3, and zlib. The TDLib library needs `libstdc++.so.6`, `libssl.so.3`, `libcrypto.so.3` and `libz.so.1`. A normal Wayland or X11 desktop provides the graphics stack. For Wayland, check the Wayland client libraries and xkbcommon. For X11, check X11, Xcursor, Xi, Xrandr, xkbcommon and its X11 integration. Installed packages and runtime versions vary by distribution.

For this trusted kit, the system linker can check missing libraries:

```sh
ldd ./syntragram
ldd ./lib/libtdjson.so
```

Audio and video file review uses `ffprobe` from FFmpeg. Saved MP4 playback also needs `ffplay`. Optional voice and audio playback uses an SDL2-compatible runtime and libsndfile 1.2+ with Opus and MP3 enabled. Voice recording also requires working microphone access and Ogg/Opus encoding support. These system dependencies are supplied by your distribution. The candidate was verified on Debian 13 x86-64 under X11. CachyOS and Wayland runtime behavior remain unverified.

## Load TDLib and configure your own account

On **Connect**, leave the library path blank and choose **Check runtime**. Syntragram uses the trusted path set by `SYNTRAGRAM_TDJSON` when configured. Otherwise it looks only for `lib/libtdjson.so` next to the actual executable. A path typed into Connect takes precedence. Bundled discovery rejects linked library paths, group- or world-writable files and bundle directories, and relative or empty search entries in `LD_LIBRARY_PATH`. The checker only runs local diagnostics.

For a repeatable offline check of the extracted kit, use:

```sh
sh tests/fixtures/native-tdlib-preflight.sh "$(realpath ./syntragram)"
```

This Linux wrapper requires util-linux and permission to create a user and network namespace. It verifies the reported source revision and local parser, and opens no Telegram session.

For future live use, obtain your own API ID and hash at [my.telegram.org](https://my.telegram.org/) under **API development tools**. Enter them on your computer. Keep them out of chat, shared launchers and repositories. This Bash example reads into a temporary launcher environment without putting the values in shell history:

```bash
(
  read -r -p 'API ID: ' SYNTRAGRAM_API_ID
  read -r -s -p 'API hash: ' SYNTRAGRAM_API_HASH
  printf '\n'
  export SYNTRAGRAM_API_ID SYNTRAGRAM_API_HASH
  exec ./syntragram
)
```

The app starts in the offline demo. Live authorization requires an explicit action in **Connect**. Preferences and saved profiles use the current user's config directory. Use a fresh `XDG_CONFIG_HOME` for an isolated demo. Launching with `--test-dc` uses separate settings and the `SYNTRAGRAM_TEST_API_ID` and `SYNTRAGRAM_TEST_API_HASH` variables. See the [source README](README.md) for test mode details.

## Add an optional desktop entry

Keep the extracted kit together. If `~/.local/bin/syntragram` is free, link it to the executable with `ln -s "$(realpath ./syntragram)" "$HOME/.local/bin/syntragram"` after creating `~/.local/bin`. The desktop entry expects that directory on your graphical session's `PATH`. Copy the included `share/applications/org.syntrachat.Syntragram.desktop` and `share/icons/hicolor/scalable/apps/org.syntrachat.Syntragram.svg` to their corresponding user data directories under `~/.local/share`. The launch-time credentials from the Bash example apply to that launch only.

## Rebuild the archive

Use Rust 1.94.0, the build prerequisites in the README, Git, Python 3 and GNU binutils. The kit packager accepts the exact verified TDLib binary identified in `TDLIB-BUILD.txt` and its pinned Git checkout for license extraction.

```sh
CARGO_PROFILE_RELEASE_STRIP=symbols cargo build --release --locked --offline
python3 packaging/linux/package.py --output-dir dist \
  --tdlib-library /absolute/path/to/libtdjson.so.1.8.72 \
  --tdlib-source /absolute/path/to/upstream-td
```

Passing neither TDLib argument produces an app-only preview. A different local TDLib build can be used via an explicit path in **Connect**. The archive and its SHA-256 sidecar have deterministic contents for identical inputs. See [TDLib preflight and source instructions](TDLIB_PREFLIGHT.md) for reproducing the upstream build.
