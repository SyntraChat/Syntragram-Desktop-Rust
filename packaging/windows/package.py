#!/usr/bin/env python3
"""Stage a locked Windows x64 release as a portable ZIP or unsigned MSIX."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
import zipfile

ROOT = Path(__file__).resolve().parents[2]
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from notices import package_notices

TARGET = "x86_64-pc-windows-msvc"
FOUNDATION = "http://schemas.microsoft.com/appx/manifest/foundation/windows10"
UAP = "http://schemas.microsoft.com/appx/manifest/uap/windows10"
RESCAP = "http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
ASSETS = ("StoreLogo.png", "Square150x150Logo.png", "Square44x44Logo.png")


def command(*args):
    return subprocess.check_output(args, cwd=ROOT, text=True, encoding="utf-8")


def validate_executable(data):
    if len(data) < 64 or data[:2] != b"MZ":
        raise ValueError("Expected an x64 Windows PE executable.")
    pe_offset = struct.unpack_from("<I", data, 0x3C)[0]
    if pe_offset < 64 or pe_offset + 26 > len(data) or data[pe_offset:pe_offset + 4] != b"PE\0\0":
        raise ValueError("Invalid PE header.")
    machine = struct.unpack_from("<H", data, pe_offset + 4)[0]
    optional_size, flags, magic = struct.unpack_from("<HHH", data, pe_offset + 20)
    if (machine != 0x8664 or magic != 0x20B or optional_size < 112
            or pe_offset + 24 + optional_size > len(data)
            or not flags & 0x0002 or flags & 0x2000):
        raise ValueError("Expected an AMD64 PE32+ executable, not a DLL or other architecture.")


def manifest(publisher, version):
    if not publisher or not publisher.strip() or publisher == "CN=REPLACE_ME":
        raise ValueError("Supply the exact Subject of the certificate that will sign the MSIX.")
    if not version or not re.fullmatch(r"[1-9][0-9]{0,4}(?:\.(?:0|[1-9][0-9]{0,4})){3}", version):
        raise ValueError("Package version must contain four integers and a nonzero major version.")
    if any(int(part) > 65535 for part in version.split(".")):
        raise ValueError("MSIX version components cannot exceed 65535.")
    for prefix, uri in (("", FOUNDATION), ("uap", UAP), ("rescap", RESCAP)):
        ET.register_namespace(prefix, uri)
    root = ET.parse(HERE / "AppxManifest.xml").getroot()
    identity = root.find(f"{{{FOUNDATION}}}Identity")
    if identity is None:
        raise ValueError("MSIX template has no Identity element.")
    identity.set("Publisher", publisher)
    identity.set("Version", version)
    return ET.tostring(root, encoding="utf-8", xml_declaration=True)


def msix_layout(directory, entries, manifest_bytes):
    for name, contents in entries.items():
        path = directory / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(contents)
    (directory / "AppxManifest.xml").write_bytes(manifest_bytes)
    assets = directory / "Assets"
    assets.mkdir(exist_ok=True)
    for name in ASSETS:
        (assets / name).write_bytes((HERE / "Assets" / name).read_bytes())


def portable_zip(path, prefix, entries):
    with zipfile.ZipFile(path, mode="x") as archive:
        for name, contents in sorted(entries.items()):
            info = zipfile.ZipInfo(f"{prefix}/{name}", (1980, 1, 1, 0, 0, 0))
            info.create_system = 3
            info.external_attr = (0o100755 if name == "syntragram.exe" else 0o100644) << 16
            archive.writestr(info, contents, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)


def publish_file(staged, destination):
    # Windows rename fails if the destination exists. A hard link gives the
    # same no-overwrite behavior on POSIX, within this output filesystem.
    if os.name == "nt":
        staged.rename(destination)
    else:
        os.link(staged, destination)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--source-sha")
    parser.add_argument("--makeappx", type=Path)
    parser.add_argument("--publisher")
    parser.add_argument("--package-version")
    args = parser.parse_args()
    if args.source_sha is not None and not re.fullmatch(r"[0-9a-f]{40}", args.source_sha):
        raise ValueError("The source revision must be a full lowercase Git SHA.")
    source = args.source_sha or "unspecified"
    manifest_bytes = None
    if args.makeappx is not None:
        if not args.makeappx.is_absolute() or not args.makeappx.is_file() or args.makeappx.name.lower() != "makeappx.exe":
            raise ValueError("Provide the full path to the installed Windows SDK MakeAppx.exe.")
        manifest_bytes = manifest(args.publisher, args.package_version)
    elif args.publisher is not None or args.package_version is not None:
        raise ValueError("An MSIX publisher and version are used together with MakeAppx.exe.")

    metadata = json.loads(command(
        "cargo", "metadata", "--locked", "--offline", "--format-version", "1",
        "--filter-platform", TARGET,
    ))
    app = next(p for p in metadata["packages"] if Path(p["manifest_path"]).resolve() == ROOT / "Cargo.toml")
    tag = f"Syntragram-{app['version']}-windows-x64"
    executable = Path(metadata["target_directory"]) / TARGET / "release" / "syntragram.exe"
    binary = executable.read_bytes()
    validate_executable(binary)
    entries = package_notices(metadata, TARGET, "Windows", command)
    entries.update(
        {
            "syntragram.exe": binary,
            "WINDOWS_PREVIEW.md": (ROOT / "WINDOWS_PREVIEW.md").read_bytes(),
            "WINDOWS_NOTIFICATIONS.md": (ROOT / "WINDOWS_NOTIFICATIONS.md").read_bytes(),
            "TDLIB_PREFLIGHT.md": (ROOT / "TDLIB_PREFLIGHT.md").read_bytes(),
            "STREAMER_MODE.md": (ROOT / "STREAMER_MODE.md").read_bytes(),
            "THIRD_PARTY_NOTICES.md": (ROOT / "THIRD_PARTY_NOTICES.md").read_bytes(),
            "BUILD-INFO.txt": (
                f"Target: {TARGET}\nSyntragram version: {app['version']}\nSource revision: {source}\n"
                f"Executable SHA-256: {hashlib.sha256(binary).hexdigest()}\n"
            ).encode(),
        }
    )
    output = args.output_dir.resolve()
    output.mkdir(parents=True, exist_ok=True)
    outputs = [f"{tag}.zip"]
    if manifest_bytes is not None:
        outputs.append(f"Syntragram-{args.package_version}-windows-x64.unsigned.msix")
    for name in outputs:
        for path in (output / name, output / f"{name}.sha256"):
            if path.exists():
                raise FileExistsError(f"Output already exists: {path}")

    with tempfile.TemporaryDirectory(dir=output, prefix=".syntragram-") as staging:
        stage = Path(staging)
        portable_zip(stage / outputs[0], tag, entries)
        if manifest_bytes is not None:
            layout = stage / "layout"
            msix_layout(layout, entries, manifest_bytes)
            subprocess.run(
                [str(args.makeappx), "pack", "/d", str(layout), "/p", str(stage / outputs[1])],
                cwd=ROOT, check=True,
            )
        for name in outputs:
            staged = stage / name
            digest = hashlib.sha256(staged.read_bytes()).hexdigest()
            checksum = stage / f"{name}.sha256"
            checksum.write_bytes(f"{digest}  {name}\n".encode())
            publish_file(staged, output / name)
            publish_file(checksum, output / checksum.name)
            print(f"{digest}  {output / name}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"Packaging failed: {error}") from None
