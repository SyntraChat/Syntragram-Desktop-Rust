# Offline TDLib preflight

Syntragram pins TDLib 1.8.72 to upstream commit `54c71aa51458b0e4ab6cab2fda1fb61a35ccf607`. The preflight runs the app's real JSON loader and checks the library's reported version and source revision. It also calls TDLib's synchronous Markdown parser on fixed synthetic text and verifies the JSON correlation tag and UTF-16 bold entity after an emoji.

Use a library you trust. Loading a shared library runs native code, and a revision reported by the library is not a signature. The preflight resolves the normal `tdjson` interface, but never creates a client ID or calls `td_send` or `td_receive`. Its synchronous calls are limited to log setup, version and revision queries, and local text parsing. It opens no GUI, creates no Telegram profile, and needs no account, credential, TDLib database, or connection.

## Build the pinned upstream library

Use a separate working directory for upstream TDLib. On Debian, the build prerequisites include a C and C++ compiler, CMake, Ninja, gperf, OpenSSL development files, and zlib development files. See the [official TDLib build instructions](https://tdlib.github.io/td/build.html) for platform-specific packages.

```sh
git clone --depth 1 --branch v1.8.72 https://github.com/tdlib/td.git upstream-td
test "$(git -C upstream-td rev-parse HEAD)" = 54c71aa51458b0e4ab6cab2fda1fb61a35ccf607
printf '%s\n' '9d1976eb178f1c62adac7397e6b88c70b8975ab1dfe42d2eb6176d22aec6e8ab  upstream-td/td/generate/scheme/td_api.tl' | sha256sum -c -
cmake -S upstream-td -B upstream-td-build -G Ninja -DCMAKE_BUILD_TYPE=Release -DTD_ENABLE_LTO=OFF
cmake --build upstream-td-build --target tdjson --parallel 2
```

Retain the Git checkout when configuring CMake so TDLib can embed its source revision. Use the library for the same architecture as the app. The full C++ library is much larger than the JSON wrapper. Reduce parallelism if compiler processes hit the host memory limit.

## Run the Linux check

Fetch the locked Cargo dependencies as described in the [README](README.md), then build Syntragram offline. From the source tree, supply full paths to the app and to the trusted input library.

```sh
cargo build --locked --offline
sh tests/fixtures/native-tdlib-preflight.sh \
  "$(realpath target/debug/syntragram)" \
  /absolute/path/to/upstream-td-build/libtdjson.so
```

For the Linux kit, omit the library argument to check the same executable-relative runtime that Connect uses. An explicitly configured launcher path still takes precedence. The wrapper requires util-linux and permission to create a Linux network namespace. It confirms the new namespace, clears Telegram credential variables, and then invokes the app. If the isolation setup fails, the wrapper stops and reports the error. Run it on a host that allows the namespace. The executable's `--preflight-tdlib /absolute/path/to/libtdjson.so` command performs the same fixed local calls when testing within an independently isolated environment.

The success message confirms the native ABI, revision, and local parser. Authorization, reconnect, delivery, and live Telegram behavior require a separate authorized test.

## Pinned request schema

The request audit compared startup and authentication parameters, forum topic listing and history, account and conversation search, text and document/photo/video sends, and forwarding with the schema at the pinned upstream revision. The audited request fields matched the schema. The real-library parser probe is local; authorization, permissions and delivery are covered by separate fixtures or live release checks.
