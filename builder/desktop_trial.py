# SPDX-License-Identifier: GPL-3.0-or-later
"""Assemble and exercise a private native desktop trial, never a release."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import platform
import re
import struct
import subprocess
import sys
import tarfile
import tempfile
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
TYPST_SHA = "39c313ea23b3bf32e9c2222837dbd65845a14423e6dfcc79d37bb460787a3031"
# Same PDFium API revision as builder/Package.ps1. Verify before opening the tar.
PDFIUM = {
    ("Linux", "x86_64"): ("linux-x64", "c6574db9540041abed514ec5ab51a764a281b9c36bee764b81397ac39ead63a8"),
    ("Darwin", "arm64"): ("mac-arm64", "ff40366e606f1e8fc60a1bc263794f386ec6ce0c891f714d87f2e7c38e324110"),
    ("Darwin", "x86_64"): ("mac-x64", "2904d29403216a75542c0aa4e3a93854962f46d1ec5cbbc1dac4dd5a4c817a0d"),
}
EXECUTABLES = {"vez", "app/zed", "app/cli", "app/vez", "app/vez-pdf", "runtime/tinymist"}

# Use the cargo layout on both OSes. On Unix init_settings resolves the absolute
# LSP path at runtime. Do not register a .app, URL handler, or system CLI.
LAUNCH = b"""#!/bin/sh
set -eu
umask 077
root=$(CDPATH= cd -P "$(dirname "$0")" && pwd -P)
profile="$root/profile"
for dir in "$profile" "$profile/config" "$profile/extensions" "$profile/home"; do
    if [ -L "$dir" ]; then echo "Extract a fresh Vez trial." >&2; exit 1; fi
done
test -f "$profile/extensions/installed/typst/extension.wasm"
test -x "$root/runtime/tinymist"
export HOME="$profile/home"
mkdir -p "$HOME"
export XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share"
export XDG_CACHE_HOME="$HOME/.cache" XDG_STATE_HOME="$HOME/.local/state"
unset FLATPAK_XDG_CONFIG_HOME FLATPAK_XDG_DATA_HOME FLATPAK_XDG_CACHE_HOME FLATPAK_XDG_STATE_HOME
unset ZED_FORCE_CLI_MODE ZED_ASKPASS_SOCKET
case "$#:${1-}" in
    1:--system-specs|1:--dump-all-actions) ;;
    *) set -- -- "$@" ;;
esac
exec "$root/app/zed" --user-data-dir "$profile" "$@"
"""


def encoded(value):
    return (json.dumps(value, indent=2, sort_keys=True) + "\n").encode()


def members(data, checksum):
    if hashlib.sha256(data).hexdigest() != checksum:
        raise ValueError("Unexpected runtime archive checksum")
    seen = set()
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        for member in archive:
            if member.isdir():
                continue
            name = member.name.removeprefix("./")
            if (not member.isfile() or name in seen or
                    not all(re.fullmatch(r"[A-Za-z0-9_-][A-Za-z0-9._-]*", part)
                            for part in name.split("/"))):
                raise ValueError("Unexpected runtime archive member")
            seen.add(name)
            yield name, archive.extractfile(member).read()


def payload(zed, cli, tinymist, typst, pdfium, target):
    release = zed / "target/release"
    if (zed / "crates/zed/RELEASE_CHANNEL").read_text().strip() != "dev":
        raise ValueError("Expected the Vez development channel")
    pin = json.loads((ROOT / "builder/tinymist.json").read_bytes())["version"]
    files = {
        "vez": LAUNCH,
        "app/zed": release / "zed",
        "app/cli": release / "cli",
        "app/vez": cli,
        "app/vez-pdf": release / "vez-pdf",
        "runtime/tinymist": tinymist,
        "profile/config/settings.json": encoded({
            "auto_update": False, "auto_install_extensions": {"html": False},
            "telemetry": {"diagnostics": False, "metrics": False}, "format_on_save": "off",
        }),
        "profile/config/keymap.json": encoded([
            {"context": "Editor && extension == typ", "bindings": {"f8": "typst::OpenPreviewToTheSide"}},
            {"context": "Editor && (extension == md || extension == markdown)",
             "bindings": {"f8": "markdown::OpenPreviewToTheSide"}},
        ]),
        "profile/extensions/index.json": ROOT / "manager/typst-index.inc",
        "example.typ": ROOT / "manager/example.typ",
        "README.ja.md": ROOT / "docs/desktop-trial.ja.md",
        "LICENSE": ROOT / "LICENSE",
        "licenses/LICENSE-APACHE": zed / "LICENSE-APACHE",
        "licenses/LICENSE-GPL": zed / "LICENSE-GPL",
        "licenses/Cargo.lock": zed / "Cargo.lock",
        "licenses/vez-core-Cargo.lock": ROOT / "core/Cargo.lock",
    }
    for name in ("tinymist", "typst-zed", "tree-sitter-typst", "ratex", "roman-numerals-rs"):
        path = ROOT / f"licenses/{name}-LICENSE.txt"
        files["licenses/" + path.name] = path
    for path in (zed / "assets/fonts").rglob("*.txt"):
        if path.stem.lower() in ("ofl", "license", "notice"):
            files["licenses/" + path.relative_to(zed / "assets").as_posix()] = path

    prefix = "profile/extensions/installed/typst/"
    for name, data in members(typst, TYPST_SHA):
        files[prefix + name] = data
    platform_id, checksum = PDFIUM[target]
    library = "libpdfium.dylib" if target[0] == "Darwin" else "libpdfium.so"
    for name, data in members(pdfium, checksum):
        if name == "lib/" + library:
            files["app/" + library] = data
        elif name.startswith("licenses/") or name in ("LICENSE", "VERSION", "args.gn", "revinfo.json"):
            files["licenses/pdfium/" + name] = data
    for name in ("app/" + library, "licenses/pdfium/LICENSE", "licenses/pdfium/licenses/pdfium.txt",
                 prefix + "extension.wasm", prefix + "extension.toml", prefix + "grammars/typst.wasm",
                 prefix + "languages/typst/config.toml"):
        if not files.get(name):
            raise ValueError("Missing trial component: " + name)

    return files, {"target": platform_id, "purpose": "private-trial", "tinymist": pin,
                   "pdfium": "chromium/8230", "pdfiumSha256": checksum,
                   "typst": "0.2.2", "typstSha256": TYPST_SHA}


def pack(path, folder, files, build):
    # Only allowlisted files, never the checkout, build tree or an existing profile.
    hashes = {}
    with tarfile.open(path, "x:gz", compresslevel=3) as archive:
        # The extension index is current only when newer than installed/.
        for name, mode in (("profile", 0o700), ("profile/extensions/installed", 0o755)):
            directory = tarfile.TarInfo(folder + "/" + name)
            directory.type, directory.mode = tarfile.DIRTYPE, mode
            archive.addfile(directory)

        def put(name, value):
            item = tarfile.TarInfo(folder + "/" + name)
            item.mode = 0o755 if name in EXECUTABLES else 0o644
            if name == "profile/extensions/index.json":
                item.mtime = 1
            if isinstance(value, Path):
                if value.is_symlink() or not value.is_file():
                    raise ValueError("Missing trial file or symlink: " + name)
                item.size, stream = value.stat().st_size, value.open("rb")
            else:
                item.size, stream = len(value), io.BytesIO(value)
            with stream:
                archive.addfile(item, stream)
                if name in EXECUTABLES:
                    stream.seek(0)
                    hashes[name] = hashlib.file_digest(stream, "sha256").hexdigest()

        for name, value in files.items():
            put(name, value)
        put("BUILD.json", encoded({**build, "sha256": hashes}))


def cli_smoke(exe, project, run):
    project.mkdir()
    source, output = project / "原稿 1.typ", project / "trial.pdf"
    source.write_text('= Trial\n\n$ x = 1.3 $ #cite(label("a/b"))\n#bibliography("refs.bib")\n',
                      encoding="utf-8")
    (project / "refs.bib").write_text(
        '@book{a/b, title={Trial}, author={Example}, year={2020}}\n'
        '@book{unused, title={Unused}, author={Example}, year={2021}}\n', encoding="utf-8")

    def check(action, *options, valid):
        args = [output] if action == "inspect" else [source, "--root", project]
        raw = run(exe, action, *args, *options, "--json")
        try:
            report = json.loads(raw)
            if not valid(report):
                raise ValueError("Unexpected result")
        except (ValueError, TypeError, KeyError, IndexError) as error:
            raise ValueError(f"app/vez {action} JSON check failed ({error}): {raw[:800]!r}") from error

    def compiled(report):
        return (report["success"] is True and report["coverage"]["compile"] == "checked"
                and isinstance(report["diagnostics"], list))

    (project / "rules.json").write_bytes(encoded({"schema": 1, "maxPages": 1, "paper": "a4",
                                                  "requiredHeadings": ["Trial"]}))
    check("check", "--ignore-system-fonts", "--layout", "--profile", "rules.json",
          valid=lambda r: compiled(r) and r["rules"] == "manuscript/4" and r["pages"] == 1
          and r["coverage"]["layout"] == "checked" and r["coverage"]["profile"] == "checked"
          and not any(d.get("code") in {"VEZ_PAPER_SIZE", "VEZ_HEADING_MISSING"} for d in r["diagnostics"]))
    if any(project.glob("*.pdf")):
        raise ValueError("app/vez check unexpectedly wrote a PDF")
    check("compile", "--ignore-system-fonts", "-o", output, valid=compiled)
    if not output.is_file() or not output.read_bytes().startswith(b"%PDF-"):
        raise ValueError("app/vez compile did not produce a PDF")
    check("outline", valid=lambda r: len(r["result"]["headings"]) == 1)
    check("refs", "--context", valid=lambda r: {e["key"]: e["used"] for e in r["result"]["entries"]}
          == {"a/b": True, "unused": False}
          and r["result"]["entries"][0]["citations"][0]["context"]["headingPath"] == ["Trial"])
    check("inspect", "--layout", valid=lambda r: r["result"]["pages"] == 1)
    check("stats", "--ignore-system-fonts", valid=lambda r: r["result"]["characters"] > 0)
    return output


def smoke(root, work, version):
    def run(*args, data=b""):
        result = subprocess.run(args, input=data, cwd=work, timeout=150, capture_output=True,
                                env={"HOME": str(work), "PATH": "/usr/bin:/bin", "TMPDIR": str(work)})
        if result.returncode:
            raise ValueError(f"{args[0].name} {args[1]} exited {result.returncode}: "
                             f"{result.stderr[-800:]!r} {result.stdout[:800]!r}")
        return result.stdout

    run(root / "app/cli", "--help")
    if not run(root / "vez", "--system-specs").strip():
        raise ValueError("Vez did not report system information using the trial profile")
    actions = json.loads(run(root / "vez", "--dump-all-actions"))["actions"]
    required = {"typst::OpenPreviewToTheSide", "markdown::OpenPreviewToTheSide", "vez::CheckManuscript"}
    if not required <= {a["name"] for a in actions}:
        raise ValueError("Missing Vez editor actions")
    compiler = root / "runtime/tinymist"
    if run(compiler, "--version").decode().splitlines()[0] != "tinymist v" + version:
        raise ValueError("Unexpected Tinymist version")
    output = cli_smoke(root / "app/vez", work / "test project", run)
    run(Path(sys.executable), "-B", "-X", "utf8", ROOT / "tests/evidence_cli.py", root / "app/vez")
    # Ask the packaged worker to rasterize the first page of the actual output.
    frame = run(root / "app/vez-pdf", "pdf-worker", output, data=struct.pack("<BII", 0, 0, 128))
    size, length = struct.unpack_from("<II", frame)
    pages, width, height, text, _ = json.loads(frame[8:8 + length])
    pixels = frame[8 + length:]
    if (size != len(frame) - 4 or pages != 1 or not text or width <= 0 or height <= 0
            or len(pixels) < 128 * 4 or len(pixels) % (128 * 4) or min(pixels) == 255):
        raise ValueError("Invalid PDFium page")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("--zed", "--cli", "--tinymist", "--typst", "--out"):
        parser.add_argument(flag, required=True, type=Path)
    parser.add_argument("--pdfium", type=Path, help="Use an already downloaded pinned archive")
    parser.add_argument("--desktop-out", type=Path, help="Also exercise native application bundles")
    parser.add_argument("--cli-notices", type=Path, help="Audited CLI dependency notices")
    parser.add_argument("--sign-identity", default="-", help="macOS signing identity, defaults to ad hoc")
    args = parser.parse_args()
    if args.desktop_out and not args.cli_notices:
        parser.error("--desktop-out requires --cli-notices")
    target = platform.system(), platform.machine()
    platform_id, _ = PDFIUM[target]
    if args.pdfium:
        pdfium = args.pdfium.read_bytes()
    else:
        url = "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/8230/"
        with urllib.request.urlopen(url + f"pdfium-{platform_id}.tgz", timeout=60) as response:
            pdfium = response.read(8 << 20)
    files, build = payload(args.zed, args.cli, args.tinymist, args.typst.read_bytes(), pdfium, target)
    for name, repo in (("zedCommit", args.zed), ("vezCommit", ROOT)):
        build[name] = subprocess.check_output(["git", "-C", repo, "rev-parse", "HEAD"], text=True).strip()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    folder = "vez-desktop-trial-" + platform_id
    with tempfile.TemporaryDirectory(dir=out) as scratch:
        archive = Path(scratch) / (folder + ".tar.gz")
        pack(archive, folder, files, build)
        work = Path(scratch) / "trial check"
        with tarfile.open(archive, "r:gz") as bundle:
            bundle.extractall(work, filter="data")
        smoke(work / folder, work, build["tinymist"])
        archive.replace(out / archive.name)
        print("Verified private desktop trial", archive.name)
    if args.desktop_out:
        import package_desktop
        for name in ("dependency-notices.zip", "RUST-PACKAGES.tsv"):
            files["licenses/" + name] = ROOT / ".build/source-bundle" / name
        package_desktop.package(args.desktop_out, target, files, build, args.cli_notices, args.sign_identity)


if __name__ == "__main__":
    main()
