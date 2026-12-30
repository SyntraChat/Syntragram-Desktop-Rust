"""Collect notices for the locked target graph without fetching anything."""
from pathlib import Path

HERE = Path(__file__).resolve().parent

NOTICE_PREFIXES = ("license", "licence", "copying", "notice", "copyright", "unlicense")
UPSTREAM_NOTICES = {
    "lyon_algorithms-1.0.22": "lyon-db98d26-MIT.txt",
    "lyon_geom-1.0.20": "lyon-db98d26-MIT.txt",
    "lyon_extra-1.1.0": "lyon-56219c9-MIT.txt",
    "lyon_path-1.0.19": "lyon-56219c9-MIT.txt",
    "rspolib-0.1.2": "rspolib-8170d99-MIT.txt",
    "clipboard-win-5.5.1": "clipboard-win-f5c82a7-BSL.txt",
    "taffy-0.10.1": "taffy-639f0ac-MIT.txt",
}



def package_notices(metadata, target, platform_name, command):
    entries = {}
    tree = command(
        "cargo", "tree", "--locked", "--offline", "--target", target,
        "--edges", "normal,build", "--prefix", "none", "--format", "{p}",
    )
    active = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    inventory = [
        f"Licenses and notices from the locked {platform_name} normal and build graph.",
        "Slint is used under its Royalty-free Desktop, Mobile, and Web Applications License.",
        "The top-level About page includes the required AboutSlint widget.",
        "Syntragram's original source has no public license designated by its owner.",
        "",
    ]
    for package in sorted(metadata["packages"], key=lambda p: (p["name"], p["version"])):
        if (package["name"], "v" + package["version"]) not in active or not package["source"]:
            continue
        key = f'{package["name"]}-{package["version"]}'
        source = Path(package["manifest_path"]).parent
        notices = set()
        if package["license_file"]:
            notices.add(source / package["license_file"])
        for path in source.iterdir():
            if not path.name.lower().startswith(NOTICE_PREFIXES):
                continue
            if path.is_dir():
                notices.update(child for child in path.rglob("*") if child.is_file())
            elif path.is_file():
                notices.add(path)
        for notice in sorted(notices):
            relative = notice.resolve().relative_to(source.resolve())
            entries[f"licenses/{key}/{relative.as_posix()}"] = notice.read_bytes()
        if not notices:
            if key not in UPSTREAM_NOTICES:
                raise ValueError(f"Missing upstream license text for {key}")
            fallback = HERE / "notice-overrides" / UPSTREAM_NOTICES[key]
            entries[f"licenses/{key}/{fallback.name}"] = fallback.read_bytes()
        inventory.append(f'{key} — {package["license"] or package["license_file"]}')
    entries["DEPENDENCY-NOTICES.txt"] = ("\n".join(inventory) + "\n").encode()
    return entries
