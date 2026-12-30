#!/usr/bin/env python3
"""Archive a previously built, locked Linux x86-64 release."""
import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from notices import package_notices

ROOT = Path(__file__).resolve().parents[2]
HERE = Path(__file__).resolve().parent
TARGET = "x86_64-unknown-linux-gnu"
DESKTOP_ID = "org.syntrachat.Syntragram"
TDLIB_VERSION = "1.8.72"
TDLIB_COMMIT = "54c71aa51458b0e4ab6cab2fda1fb61a35ccf607"
TDLIB_SHA256 = "1f694a7b09b012a22f2fa31f27e47056792a66402783cca07b0713959846df92"
TDLIB_SCHEMA_SHA256 = "9d1976eb178f1c62adac7397e6b88c70b8975ab1dfe42d2eb6176d22aec6e8ab"


def command(*args):
    return subprocess.check_output(
        args, cwd=ROOT, env={**os.environ, "LC_ALL": "C"}, text=True
    )


def runtime_report(binary, *, tdlib=False):
    label = "Bundled TDLib" if tdlib else "Syntragram executable"
    header = command("readelf", "-h", str(binary))
    if "ELF64" not in header or "X86-64" not in header:
        raise ValueError(f"{label} must be Linux x86-64 ELF.")
    dynamic = command("readelf", "-d", str(binary))
    if "(RPATH)" in dynamic or "(RUNPATH)" in dynamic:
        raise ValueError(f"{label} must resolve libraries through the system loader.")
    needed = sorted(re.findall(r"\(NEEDED\).*\[([^\]]+)\]", dynamic))
    if tdlib:
        if f"[libtdjson.so.{TDLIB_VERSION}]" not in dynamic:
            raise ValueError("The bundled runtime has an unexpected ELF SONAME.")
    else:
        if "ld-linux-x86-64.so.2" not in command("readelf", "-lW", str(binary)):
            raise ValueError("Expected a GNU/Linux x86-64 release executable.")
        if any("tdjson" in library.lower() for library in needed):
            raise ValueError("The executable must load TDLib on demand.")

    symbol_table = command("readelf", "-V", str(binary))
    floors = []
    for prefix in ("GLIBC", "GLIBCXX", "CXXABI", "OPENSSL", "ZLIB"):
        versions = re.findall(rf"Name: {prefix}_([\d.]+)", symbol_table)
        if versions:
            floor = max(versions, key=lambda version: tuple(map(int, version.split("."))))
            floors.append(f"{prefix}_{floor}")
    if "not found" in command("ldd", str(binary)):
        raise ValueError(f"A system dependency of {label} is unavailable on the packaging host.")
    return (
        f"{label} ({TARGET})\n"
        "Required symbol versions: " + ", ".join(floors) + "\n"
        "Direct system libraries: " + ", ".join(needed) + "\n"
        f"SHA-256: {hashlib.sha256(binary.read_bytes()).hexdigest()}\n"
    )


def checkout_commit(path):
    git = subprocess.run(
        ["git", "-C", str(path), "rev-parse", "--verify", "HEAD"],
        capture_output=True, text=True, check=False,
    )
    return git.stdout.strip() if git.returncode == 0 else None


def bundle_tdlib(library, checkout):
    library = library.resolve(strict=True)
    contents = library.read_bytes()
    if hashlib.sha256(contents).hexdigest() != TDLIB_SHA256:
        raise ValueError("The TDLib binary does not match the verified candidate build.")
    if checkout_commit(checkout) != TDLIB_COMMIT:
        raise ValueError("The TDLib license checkout is not at the pinned upstream revision.")

    entries = {"lib/libtdjson.so": contents}
    for upstream_path, package_name in (
        ("LICENSE_1_0.txt", "Boost-Software-License.txt"),
        ("sqlite/sqlite/LICENSE", "SQLCipher-License.txt"),
    ):
        entries[f"licenses/tdlib/{package_name}"] = subprocess.check_output([
            "git", "-C", str(checkout), "show", f"{TDLIB_COMMIT}:{upstream_path}",
        ])
    entries["TDLIB-BUILD.txt"] = (
        f"TDLib {TDLIB_VERSION}\n"
        f"Upstream source: https://github.com/tdlib/td/tree/{TDLIB_COMMIT}\n"
        f"TDLib source commit: {TDLIB_COMMIT}\n"
        f"td/generate/scheme/td_api.tl SHA-256: {TDLIB_SCHEMA_SHA256}\n"
        f"Exact bundled lib/libtdjson.so SHA-256: {TDLIB_SHA256}\n"
        "Built on Debian 13 x86-64 with GCC 14.2, CMake 3.31.6 and Ninja 1.12.1.\n"
        "Upstream tdjson target, Release configuration, -O0 -g0 -DNDEBUG, PCH enabled, LTO disabled.\n"
        "The shared library bytes are unchanged from the successful native offline preflight.\n"
        "TDLib copyright Aliaksei Levin and Arseny Smirnov, Boost Software License 1.0.\n"
        "The build links the upstream SQLCipher amalgamation. Its license accompanies TDLib.\n"
        "OpenSSL, zlib, glibc and the C++ runtime come from the host system.\n"
    ).encode()
    return entries, runtime_report(library, tdlib=True)


def write_archive(path, entries, epoch):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as output:
        temporary = Path(output.name)
    try:
        with temporary.open("wb") as raw, gzip.GzipFile(
            filename="", mode="wb", fileobj=raw, mtime=epoch, compresslevel=9
        ) as compressed, tarfile.open(fileobj=compressed, mode="w|", format=tarfile.USTAR_FORMAT) as archive:
            for filename, contents in sorted(entries.items()):
                info = tarfile.TarInfo(f"{path.name.removesuffix('.tar.gz')}/{filename}")
                info.size = len(contents)
                info.mode = 0o755 if filename == "syntragram" else 0o644
                info.mtime = epoch
                archive.addfile(info, io.BytesIO(contents))
        temporary.replace(path)
    finally:
        temporary.unlink(missing_ok=True)
    sha = hashlib.sha256(path.read_bytes()).hexdigest()
    path.with_suffix(path.suffix + ".sha256").write_text(f"{sha}  {path.name}\n")
    print(f"{sha}  {path}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", type=Path, default=ROOT / "dist")
    parser.add_argument("--tdlib-library", type=Path, help="Exact verified TDLib shared library")
    parser.add_argument("--tdlib-source", type=Path, help="Pinned official checkout for TDLib notices")
    args = parser.parse_args()
    if (args.tdlib_library is None) != (args.tdlib_source is None):
        parser.error("--tdlib-library and --tdlib-source must be supplied together")
    metadata = json.loads(command(
        "cargo", "metadata", "--locked", "--offline", "--format-version", "1",
        "--filter-platform", TARGET,
    ))
    app = next(p for p in metadata["packages"] if Path(p["manifest_path"]) == ROOT / "Cargo.toml")
    binary = Path(metadata["target_directory"]) / "release" / "syntragram"
    entries = package_notices(metadata, TARGET, "Linux", command)
    revision = checkout_commit(ROOT) or "source tree without Git metadata"
    build_info = f"Syntragram source revision: {revision}\n\n" + runtime_report(binary)
    if args.tdlib_library is not None:
        tdlib_entries, report = bundle_tdlib(args.tdlib_library, args.tdlib_source)
        entries.update(tdlib_entries)
        build_info += "\n" + report
    build_info += "\nThe graphics backend loads more system libraries at runtime. See LINUX_PREVIEW.md.\n"
    entries.update({
        "syntragram": binary.read_bytes(),
        "BUILD-INFO.txt": build_info.encode(),
        "LINUX_PREVIEW.md": (ROOT / "LINUX_PREVIEW.md").read_bytes(),
        "THIRD_PARTY_NOTICES.md": (ROOT / "THIRD_PARTY_NOTICES.md").read_bytes(),
        f"share/applications/{DESKTOP_ID}.desktop": (HERE / f"{DESKTOP_ID}.desktop").read_bytes(),
        f"share/icons/hicolor/scalable/apps/{DESKTOP_ID}.svg": (ROOT / "ui/mark.svg").read_bytes(),
    })
    for document in ("README.md", "TDLIB_PREFLIGHT.md", "RELEASE_READINESS.md", "STREAMER_MODE.md",
                     "WINDOWS_NOTIFICATIONS.md", "tests/fixtures/native-tdlib-preflight.sh"):
        entries[document] = (ROOT / document).read_bytes()
    args.output_dir.mkdir(parents=True, exist_ok=True)
    suffix = "-tdlib-kit" if args.tdlib_library is not None else ""
    path = args.output_dir / f"Syntragram-{app['version']}-linux-x86_64{suffix}.tar.gz"
    epoch = int(os.getenv("SOURCE_DATE_EPOCH", "0"))
    write_archive(path, entries, epoch)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"Packaging failed: {error}") from None
