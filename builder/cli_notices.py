# SPDX-License-Identifier: GPL-3.0-or-later
"""Bundle third-party notices for a native build of the standalone Vez CLI."""

import argparse
import hashlib
import io
import json
import re
import subprocess
import tomllib
import zipfile
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
CORE = ROOT / "core"
NOTICE = re.compile(
    r"^(licen[sc]e|notice|font_notice|copying|copyright|authors|unlicense|ofl)(?:$|[-_.])",
    re.IGNORECASE,
)


def dependencies(project=CORE):
    version = subprocess.check_output(["rustc", "-vV"], cwd=project, encoding="utf-8")
    target = next(line.split(": ", 1)[1] for line in version.splitlines() if line.startswith("host: "))
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target],
        cwd=project,
    ))
    graph = metadata["resolve"]
    nodes = {node["id"]: node["deps"] for node in graph["nodes"]}
    pending = [graph["root"]]
    seen = set()
    while pending:
        current = pending.pop()
        if current in seen:
            continue
        seen.add(current)
        for dep in nodes[current]:
            if any(edge["kind"] != "dev" for edge in dep["dep_kinds"]):
                pending.append(dep["pkg"])
    seen.remove(graph["root"])
    packages = [pkg for pkg in metadata["packages"] if pkg["id"] in seen]
    return target, sorted(packages, key=lambda p: (p["name"], p["version"]))


def notices(pkg):
    # Cargo reports the selected registry or Git checkout, including patched crates.
    root = Path(pkg["manifest_path"]).resolve().parent
    paths = {path for path in root.rglob("*") if NOTICE.match(path.name) and path.is_file()}
    if pkg["license_file"]:
        paths.add(root / pkg["license_file"])
    files = {}
    for path in sorted(paths):
        relative = path.relative_to(root)
        if (path.resolve() != path or ".." in relative.parts
                or "\\" in relative.as_posix() or ":" in relative.as_posix()):
            raise ValueError(f"Unsafe notice path for {pkg['name']}")
        files[relative.as_posix()] = path.read_bytes()

    # These published Typst crates declare Apache-2.0 but omit the text.
    # The checked-in copy is the standard text with the unfilled appendix.
    if (not files and pkg["name"] in {"typst-syntax", "typst-timing", "typst-utils"}
            and pkg["license"] == "Apache-2.0"):
        apache = (ROOT / "licenses/typst-zed-LICENSE.txt").read_bytes()
        if b"Copyright [yyyy] [name of copyright owner]" not in apache:
            raise ValueError("Expected the standard Apache-2.0 text")
        files["LICENSE-APACHE"] = apache
    # Crates.io omits the workspace licence. The upstream commit is from
    # .cargo_vcs_info.json: AA-Turner/roman-numerals@ec81337f99d8b557a6fce10f674c054050551444
    if (not files and pkg["name"] == "roman-numerals-rs" and pkg["version"] == "3.1.0"
            and pkg["license"] == "0BSD OR CC0-1.0"):
        text = (ROOT / "licenses/roman-numerals-rs-LICENSE.txt").read_bytes()
        if hashlib.sha256(text).hexdigest() != "c744ffc7e120b22e6620b613298dc003a2613c0ae489ee414fb1d473f24f916f":
            raise ValueError("Expected the original roman-numerals LICENCE.rst")
        files["LICENCE.rst"] = text
    if not files or not all(files.values()):
        raise ValueError(f"Missing license text for {pkg['name']} {pkg['version']}")
    return files


def write(archive, name, data):
    entry = zipfile.ZipInfo(name)  # Fixed timestamp, no host paths or permissions.
    entry.create_system = 3
    entry.external_attr = 0o100644 << 16
    archive.writestr(entry, data, compress_type=zipfile.ZIP_DEFLATED)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--manager", action="store_true", help="Collect the native Windows manager dependencies")
    args = parser.parse_args()
    out = args.out
    project = ROOT / "manager" if args.manager else CORE
    target, packages = dependencies(project)
    with (project / "Cargo.lock").open("rb") as src:
        locked = {(p["name"], p["version"], p.get("source")): p for p in tomllib.load(src)["package"]}
    rows = []
    contents = io.BytesIO()
    with zipfile.ZipFile(contents, "w") as archive:
        for pkg in packages:
            name, version, source = pkg["name"], pkg["version"], pkg["source"]
            dep = locked[name, version, source]
            row = {"name": name, "version": version, "license": pkg["license"], "files": []}
            if source and source.startswith("registry+"):
                row["checksum"] = dep["checksum"]
            elif source and source.startswith("git+") and re.fullmatch("[a-f0-9]{40}", source.split("#")[-1]):
                row["gitRevision"] = source.split("#")[-1]
            else:
                raise ValueError(f"Unsupported dependency source for {name} {version}")
            for filename, data in notices(pkg).items():
                path = f"{name}-{version}/{filename}"
                write(archive, path, data)
                row["files"].append(path)
            rows.append(row)
        index = json.dumps({"target": target, "packages": rows}, indent=2) + "\n"
        write(archive, "RUST-PACKAGES.json", index)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(contents.getvalue())
    print(f"Bundled notices for {len(rows)} Rust dependencies on {target}")


if __name__ == "__main__":
    main()
