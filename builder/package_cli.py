# SPDX-License-Identifier: GPL-3.0-or-later
"""Build and smoke-test a standalone Vez CLI candidate on its target OS."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tarfile
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
WINDOWS = os.name == "nt"
VEZ = "vez.exe" if WINDOWS else "vez"
ENGINE = "tinymist.exe" if WINDOWS else "tinymist"


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def run(binary, work, *args):
    # Use a fresh user profile and no PATH, editor settings or font overrides.
    profile = work.parent / (work.name + "-profile")
    profile.mkdir(exist_ok=True)
    env = {key: os.environ[key] for key in ("SYSTEMROOT", "SYSTEMDRIVE", "WINDIR") if key in os.environ}
    env.update(PATH="", HOME=str(profile), USERPROFILE=str(profile), APPDATA=str(profile),
               LOCALAPPDATA=str(profile), TMP=str(profile), TEMP=str(profile), TMPDIR=str(profile))
    return subprocess.run([str(binary), *args], cwd=work, env=env, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, check=True, timeout=150).stdout


def version(binary, name):
    banner = run(binary, binary.parent, "--version").decode("utf-8").partition("\n")[0].strip()
    match = re.fullmatch(name + r" v?(\d+\.\d+\.\d+(?:[-+][\w.-]+)?)", banner, re.ASCII)
    if not match:
        raise ValueError(f"Unexpected {name} version banner")
    return match[1]


def bundle(stage, archive, names):
    # Set archive metadata explicitly to omit build paths, owner names and times.
    if WINDOWS:
        with zipfile.ZipFile(archive, "x") as dest:
            for name in names:
                item = zipfile.ZipInfo(name)
                item.compress_type = zipfile.ZIP_DEFLATED
                with (stage / name).open("rb") as src, dest.open(item, "w") as out:
                    shutil.copyfileobj(src, out)
    else:
        with archive.open("xb") as raw, gzip.GzipFile(
            filename="", fileobj=raw, mode="wb", compresslevel=6, mtime=0
        ) as stream, tarfile.open(fileobj=stream, mode="w|") as dest:
            for name in names:
                item = tarfile.TarInfo(name)
                item.size = (stage / name).stat().st_size
                item.mode = 0o755 if name in (VEZ, ENGINE) else 0o644
                with (stage / name).open("rb") as src:
                    dest.addfile(item, src)


def verify(archive, work, build):
    extracted = work.parent / "unpacked"
    if WINDOWS:
        with zipfile.ZipFile(archive) as src:
            src.extractall(extracted)
    else:
        with tarfile.open(archive, "r:gz") as src:
            src.extractall(extracted, filter="data")
    if json.loads((extracted / "BUILD.json").read_bytes()) != build:
        raise ValueError("CLI build manifest mismatch")
    for name, expected in build["sha256"].items():
        if digest(extracted / name) != expected:
            raise ValueError(f"CLI archive checksum mismatch for {name}")

    # Run outside the extracted folder. Only the program's own directory can
    # provide the compiler. A source-only check would not verify this.
    main = work / "原稿 1.typ"
    main.write_text("= Résumé\n\n$ x = 1.3 $\n", encoding="utf-8")
    pdf = work / "output.pdf"
    revisions = []
    for action in ("check", "compile"):
        args = [action, main.name, "--ignore-system-fonts", "--json"]
        if action == "compile":
            args.extend(["-o", pdf.name])
        report = json.loads(run(extracted / VEZ, work, *args))
        if (report["success"] is not True or report["coverage"]["compile"] != "checked"
                or report["conditions"]["system"] is not False or report["main"] != main.name
                or report["conditions"]["tinymist"] != "tinymist v" + build["tinymist"]):
            raise ValueError(f"Unexpected archived CLI {action} result")
        revisions.append(report["revision"])
        if action == "check" and set(work.iterdir()) != {main}:
            raise ValueError("Checking a manuscript wrote unexpected files")
    with pdf.open("rb") as output:
        if output.read(5) != b"%PDF-" or revisions[0] != revisions[1]:
            raise ValueError("Archived CLI failed to compile the checked manuscript")
    # The two source commands must run using only the CLI, with no PATH and
    # no extra helper. Use a slash in the cite key and a non-ASCII chapter.
    main.write_text('= Intro\n#include "章.typ"\n#bibliography("refs.bib")', encoding="utf-8")
    (work / "章.typ").write_text('== Results\n#cite(label("a/b"))', encoding="utf-8")
    (work / "refs.bib").write_text('@book{a/b,title={Study}}\n@book{other,title={Other}}', encoding="utf-8")
    outline = json.loads(run(extracted / VEZ, work, "outline", main.name, "--json"))
    refs = json.loads(run(extracted / VEZ, work, "refs", main.name, "--unused", "--json"))
    if ([row["title"] for row in outline["result"]["headings"]] != ["Intro", "Results"]
            or [row["key"] for row in refs["result"]["entries"]] != ["other"]):
        raise ValueError("Archived CLI failed to resolve the included chapter or citations")
    source = '@article{k,doi={https://doi.org/10.1234/example}}'
    bib = work / "refs.bib"
    bib.write_text(source, encoding="utf-8")
    review = json.loads(run(extracted / VEZ, work, "fix", main.name, "--json"))["result"]
    offline = json.loads(run(extracted / VEZ, work, "refs", main.name, "--verify", "--offline-cache", "--json"))
    if (review["applied"] or len(review["edits"]) != 1 or not review["diff"]
            or offline["result"]["entries"][0]["reason"] != "cache_miss"
            or bib.read_text(encoding="utf-8") != source or (work / ".vez").exists()):
        raise ValueError("Archived CLI verification or read-only fix preview failed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("--vez", "--tinymist", "--notices", "--out"):
        parser.add_argument(flag, type=Path, required=True)
    args = parser.parse_args()
    files = {
        VEZ: args.vez,
        ENGINE: args.tinymist,
        "README.md": ROOT / "core/README.md",
        "docs/commands.md": ROOT / "docs/commands.md",
        "docs/commands.ja.md": ROOT / "docs/commands.ja.md",
        "docs/skills/vez-manuscript/SKILL.md": ROOT / "docs/skills/vez-manuscript/SKILL.md",
        "builder/tinymist.json": ROOT / "builder/tinymist.json",
        "LICENSE": ROOT / "LICENSE",
        "licenses/tinymist-LICENSE.txt": ROOT / "licenses/tinymist-LICENSE.txt",
        "dependency-notices.zip": args.notices,
    }
    system = {"Windows": "windows", "Darwin": "macos", "Linux": "linux"}[platform.system()]
    machine = platform.machine().lower()
    arch = {"amd64": "x86_64", "arm64": "aarch64"}.get(machine, machine)
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".vez-cli-", dir=out) as temp:
        stage = Path(temp) / "payload"
        work = Path(temp) / "project"
        work.mkdir()
        for name, source in files.items():
            target = stage / name
            target.parent.mkdir(parents=True, exist_ok=True)
            if name == "README.md":
                text = source.read_text(encoding="utf-8").replace("](../", "](")
                target.write_text(text, encoding="utf-8", newline="\n")
            elif name.startswith("docs/commands"):
                text = source.read_text(encoding="utf-8").replace("](../core/README.md)", "](../README.md)")
                text = re.sub(r"\]\(((?:guide|actions|features|settings)(?:\.ja)?\.md)\)",
                              r"](https://github.com/Nevaseme/Vez/blob/main/docs/\1)", text)
                target.write_text(text, encoding="utf-8", newline="\n")
            else:
                shutil.copyfile(source, target)
            if not WINDOWS and name in (VEZ, ENGINE):
                target.chmod(0o755)
        with zipfile.ZipFile(stage / "dependency-notices.zip") as notices:
            if not any(item.file_size for item in notices.infolist()) or notices.testzip():
                raise ValueError("Missing or corrupt CLI dependency notices")
        build = {
            "platform": system, "arch": arch,
            "version": version(stage / VEZ, "vez-core"),
            "tinymist": version(stage / ENGINE, "tinymist"),
            "sha256": {name: digest(stage / name) for name in files},
        }
        (stage / "BUILD.json").write_text(json.dumps(build, indent=2, sort_keys=True) + "\n",
                                          encoding="utf-8", newline="\n")
        suffix = ".zip" if WINDOWS else ".tar.gz"
        archive = Path(temp) / f"vez-cli-{build['version']}-{system}-{arch}{suffix}"
        bundle(stage, archive, [*files, "BUILD.json"])
        verify(archive, work, build)
        archive.replace(out / archive.name)
        print(f"Verified {archive.name} with the bundled Tinymist")


if __name__ == "__main__":
    main()
