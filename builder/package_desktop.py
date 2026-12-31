# SPDX-License-Identifier: GPL-3.0-or-later
"""Package the verified native desktop payload without a writable installation profile."""
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import plistlib
import tomllib
import shutil
import subprocess
import tarfile
import tempfile

from desktop_trial import ROOT, encoded, cli_smoke

BUNDLE_ID = "io.github.Nevaseme.Vez"
PROGRAMS = ("zed", "cli", "vez", "vez-pdf", "tinymist")


def locations(target):
    if target == ("Linux", "x86_64"):
        return "Vez-linux-x86_64", "Vez", "bin", "share/vez"
    if target in (("Darwin", "arm64"), ("Darwin", "x86_64")):
        return "Vez-macos-" + target[1], "Vez.app", "Contents/MacOS", "Contents/Resources/vez"
    raise ValueError("Unsupported Vez desktop target")


def version():
    with (ROOT / "manager/Cargo.toml").open("rb") as manifest:
        return tomllib.load(manifest)["package"]["version"]


def layout(target, files, build, notices):
    _, _, binaries, resources = locations(target)
    mac = target[0] == "Darwin"
    library = "libpdfium.dylib" if mac else "libpdfium.so"
    result = {
        binaries + "/" + name: files["app/" + name] for name in (*PROGRAMS[:-1], library)
    }
    result[binaries + "/tinymist"] = files["runtime/tinymist"]
    result[resources + "/desktop.json"] = encoded({"format": "vez-desktop/1", "version": version()})
    result[resources + "/licenses/cli-notices.zip"] = notices
    result[resources + "/vez.png"] = ROOT / "builder/vez.png"
    result[resources + "/SKILL.md"] = ROOT / "docs/skills/vez-manuscript/SKILL.md"
    result[resources + "/BUILD.json"] = encoded({**build, "purpose": "desktop", "version": version()})
    for name, data in files.items():
        if name.startswith(("profile/", "licenses/")) or name in ("LICENSE", "example.typ"):
            result[resources + "/" + name] = data
    if mac:
        result["Contents/Info.plist"] = plistlib.dumps({
            "CFBundleIdentifier": BUNDLE_ID,
            "CFBundleName": "Vez", "CFBundleDisplayName": "Vez",
            "CFBundlePackageType": "APPL", "CFBundleExecutable": "zed",
            "CFBundleIconFile": "Vez.icns",
            "CFBundleShortVersionString": version(), "CFBundleVersion": version(),
            "NSHighResolutionCapable": True,
            "CFBundleDocumentTypes": [{
                "CFBundleTypeName": "Typst document", "CFBundleTypeExtensions": ["typ"],
                "CFBundleTypeRole": "Editor", "LSHandlerRank": "Alternate",
            }, {
                "CFBundleTypeName": "Markdown document", "CFBundleTypeExtensions": ["md", "markdown"],
                "CFBundleTypeRole": "Editor", "LSHandlerRank": "Alternate",
            }, {
                "CFBundleTypeName": "PDF", "LSItemContentTypes": ["com.adobe.pdf"],
                "CFBundleTypeRole": "Viewer", "LSHandlerRank": "Alternate",
            }],
        })
    else:
        result["register-desktop.sh"] = ROOT / "builder/register-desktop.sh"
    return result


def stage(root, target, files):
    binaries = locations(target)[2]
    root.mkdir()
    for name, data in files.items():
        path = PurePosixPath(name)
        if path.is_absolute() or ".." in path.parts or "\\" in name or ":" in name:
            raise ValueError("Invalid desktop package path")
        dest = root / path
        dest.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(data, Path):
            if data.is_symlink() or not data.is_file():
                raise ValueError("Missing or linked desktop component " + name)
            shutil.copyfile(data, dest)
        else:
            dest.write_bytes(data)
        executable = (path.parent.as_posix() == binaries and path.name in PROGRAMS)
        dest.chmod(0o755 if executable or name == "register-desktop.sh" else 0o644)


def sign_macos(root, identity, work):
    """Sign nested native code first. Ad hoc CI signatures are only for local tests."""
    resources = root / "Contents/Resources"
    icon = work / "Vez.iconset"
    icon.mkdir()
    for size in (16, 32, 128, 256, 512):
        for scale, suffix in ((1, ""), (2, "@2x")):
            dest = icon / f"icon_{size}x{size}{suffix}.png"
            subprocess.run(["sips", "--resampleHeightWidth", str(size * scale), str(size * scale), resources / "vez/vez.png",
                            "--out", dest], check=True, stdout=subprocess.DEVNULL)
    subprocess.run(["iconutil", "-c", "icns", icon, "-o", resources / "Vez.icns"], check=True)
    sign = ["codesign", "--force", "--sign", identity]
    if identity != "-":
        sign.extend(["--timestamp", "--options", "runtime"])
    for child in ("libpdfium.dylib", "cli", "vez", "tinymist", "vez-pdf"):
        subprocess.run([*sign, root / "Contents/MacOS" / child], check=True)
    subprocess.run([*sign, root], check=True)
    subprocess.run(["codesign", "--verify", "--strict", "--deep", root], check=True)


def smoke(root, work, target):
    mac = target[0] == "Darwin"
    binary = root / locations(target)[2]
    home = work / "test user"
    home.mkdir()
    env = {"HOME": str(home), "PATH": "/usr/bin:/bin", "TMPDIR": str(work),
           "XDG_DATA_HOME": str(home / "data"), "XDG_CONFIG_HOME": str(home / "preferences")}
    data = home / ("Library/Application Support/Vez" if mac else "data/vez")
    config = data / "config" if mac else home / "preferences/vez"

    def run(*args):
        result = subprocess.run(args, env=env, cwd=work, capture_output=True, timeout=150)
        if result.returncode:
            raise ValueError(f"Failed {args[0].name} {args[1]}: {result.stderr[-800:]!r} {result.stdout[:800]!r}")
        return result.stdout

    # Prevent a launcher from accidentally using writable paths in the bundle.
    dirs = [root] + [p for p in root.rglob("*") if p.is_dir()]
    for path in dirs:
        path.chmod(0o555)
    try:
        capabilities = json.loads(run(binary / "vez", "capabilities", "--json"))
        if not all(capabilities["companions"].get(key) for key in ("desktop", "pdf", "tinymist")) or data.exists():
            raise ValueError("Desktop discovery must be read-only and locate all companions")
        actions = json.loads(run(binary / "zed", "--dump-all-actions"))["actions"]
        if "vez::CheckManuscript" not in {item["name"] for item in actions}:
            raise ValueError("Missing editor action")
        extension = data / "extensions/installed/typst/extension.wasm"
        settings = config / "settings.json"
        if not extension.is_file() or not settings.is_file():
            raise ValueError("Vez failed to initialize its user profile")
        settings.write_text('{"font_size":17}', encoding="utf-8")
        if not run(binary / "zed", "--system-specs").strip() or settings.read_text() != '{"font_size":17}':
            raise ValueError("Second launch replaced the user settings")
        cli_smoke(binary / "vez", work / "日本語の原稿", run)
        if not mac:
            run(root / "register-desktop.sh", "--install")
            entry = home / "data/applications" / (BUNDLE_ID + ".desktop")
            escaped = str(binary / "zed").replace("%", "%%")
            if f'Exec="{escaped}" %F' not in entry.read_text(encoding="utf-8").splitlines():
                raise ValueError("Invalid desktop entry")
            run(root / "register-desktop.sh", "--uninstall")
            if entry.exists() or not settings.is_file():
                raise ValueError("Desktop unregistration must preserve the profile")
    finally:
        for path in dirs:
            path.chmod(0o755)


def package(output, target, files, build, notices, identity="-"):
    stem, folder, _, _ = locations(target)
    output = output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output) as temp:
        work = Path(temp)
        image = work / "payload"
        image.mkdir()
        root = image / folder
        stage(root, target, layout(target, files, build, notices))
        if target[0] == "Darwin":
            sign_macos(root, identity, work)
        archive = work / (stem + ".tar.gz")
        with tarfile.open(archive, "x:gz", compresslevel=3) as bundle:
            bundle.add(root, arcname=folder)
        trial = work / "Read Only"
        with tarfile.open(archive) as bundle:
            bundle.extractall(trial, filter="data")
        smoke(trial / folder, trial, target)
        products = [archive]
        if target[0] == "Darwin":
            dmg = work / (stem + ".dmg")
            subprocess.run(["hdiutil", "create", "-volname", "Vez", "-srcfolder", image,
                            "-format", "UDZO", dmg], check=True)
            subprocess.run(["hdiutil", "verify", dmg], check=True)
            products.append(dmg)
        for product in products:
            with product.open("rb") as src:
                digest = hashlib.file_digest(src, "sha256").hexdigest()
            product.replace(output / product.name)
            (output / (product.name + ".sha256")).write_text(
                digest + "  " + product.name + "\n", encoding="ascii", newline="\n")
            print("Verified", product.name, digest)
