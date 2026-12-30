from pathlib import Path
import struct
import tempfile
import unittest
import xml.etree.ElementTree as ET
import zipfile

from package import FOUNDATION, RESCAP, UAP, manifest, msix_layout, portable_zip, validate_executable


def synthetic_pe(machine=0x8664, magic=0x20B, flags=0x0002):
    payload = bytearray(200)
    payload[:2] = b"MZ"
    struct.pack_into("<I", payload, 0x3C, 64)
    payload[64:68] = b"PE\0\0"
    struct.pack_into("<H", payload, 68, machine)
    struct.pack_into("<HHH", payload, 84, 112, flags, magic)
    return bytes(payload)


class PackagingTest(unittest.TestCase):
    def test_architecture_and_executable_validation(self):
        validate_executable(synthetic_pe())
        for invalid in (
            b"MZ", synthetic_pe()[:90], synthetic_pe(machine=0x14C),
            synthetic_pe(magic=0x10B), synthetic_pe(flags=0x2002),
        ):
            with self.subTest(size=len(invalid)), self.assertRaises(ValueError):
                validate_executable(invalid)

    def test_portable_archive_is_repeatable(self):
        entries = {"syntragram.exe": synthetic_pe(), "WINDOWS_PREVIEW.md": b"Local guide"}
        with tempfile.TemporaryDirectory() as temp:
            first, second = Path(temp) / "first.zip", Path(temp) / "second.zip"
            portable_zip(first, "preview", entries)
            portable_zip(second, "preview", dict(reversed(entries.items())))
            self.assertEqual(first.read_bytes(), second.read_bytes())
            with zipfile.ZipFile(first) as archive:
                self.assertEqual(archive.namelist(), [f"preview/{name}" for name in sorted(entries)])
                self.assertEqual(archive.read("preview/syntragram.exe"), entries["syntragram.exe"])
                for item in archive.infolist():
                    self.assertEqual(item.date_time, (1980, 1, 1, 0, 0, 0))
            with self.assertRaises(FileExistsError):
                portable_zip(first, "preview", entries)

    def test_msix_identity_assets_and_full_trust_entry(self):
        publisher = 'CN="Preview & Test"'
        contents = manifest(publisher, "1.2.3.4")
        root = ET.fromstring(contents)
        identity = root.find(f"{{{FOUNDATION}}}Identity")
        self.assertEqual(identity.attrib, {
            "Name": "SyntraChat.Syntragram", "Publisher": publisher,
            "Version": "1.2.3.4", "ProcessorArchitecture": "x64",
        })
        entry = root.find(f".//{{{FOUNDATION}}}Application")
        self.assertEqual(entry.attrib, {
            "Id": "Syntragram", "Executable": "syntragram.exe",
            "EntryPoint": "Windows.FullTrustApplication",
        })
        self.assertEqual(root.find(f".//{{{RESCAP}}}Capability").get("Name"), "runFullTrust")
        with tempfile.TemporaryDirectory() as temp:
            stage = Path(temp)
            msix_layout(stage, {"syntragram.exe": synthetic_pe()}, contents)
            self.assertEqual((stage / "AppxManifest.xml").read_bytes(), contents)
            logo = root.find(f".//{{{FOUNDATION}}}Logo")
            visuals = entry.find(f"{{{UAP}}}VisualElements")
            for name, size in [
                (logo.text, 50),
                (visuals.get("Square44x44Logo"), 44),
                (visuals.get("Square150x150Logo"), 150),
            ]:
                image = (stage / name.replace("\\", "/")).read_bytes()
                self.assertEqual(image[:8], b"\x89PNG\r\n\x1a\n")
                self.assertEqual(struct.unpack_from(">II", image, 16), (size, size))
            self.assertEqual(len([file for file in stage.rglob("*") if file.is_file()]), 5)

    def test_manifest_requires_explicit_publisher_and_valid_version(self):
        for publisher, version in [
            ("CN=REPLACE_ME", "1.0.0.0"), ("  ", "1.0.0.0"), ("CN=Test", "0.1.0.0"),
            ("CN=Test", "1.0.0"), ("CN=Test", "1.65536.0.0"),
        ]:
            with self.subTest(version=version), self.assertRaises(ValueError):
                manifest(publisher, version)
