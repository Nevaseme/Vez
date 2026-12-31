# SPDX-License-Identifier: GPL-3.0-or-later
"""Choose an editor build or reuse a verified core from an immutable release."""
import argparse
from datetime import datetime, timedelta, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REPO = os.environ.get("GITHUB_REPOSITORY", "Nevaseme/Vez")
TARGET = "x86_64-pc-windows-msvc"
TAG = r"v(\d+\.\d+\.\d+)-r[1-9][0-9]{0,16}"
PACKAGE = "Zed-Typst-Windows-x64.zip"
SOURCES = ("editor-sources.zip", "dependency-sources.zip")
CORE = ("app/Zed.exe", "app/vez-pdf.exe", "app/bin/zed.exe", "app/conpty.dll", "app/x64/OpenConsole.exe",
        "licenses/LICENSE-APACHE", "licenses/LICENSE-GPL", "licenses/dependency-notices.zip",
        "licenses/RUST-PACKAGES.tsv", *SOURCES)
OBSOLETE_LOADER = "app/WebView2Loader.dll"
PREVIEW_MODULES = (
    "writing_formula.rs", "writing_corrections.rs", "writing_review.rs",
    "writing_sources.rs",
    "writing_spell.rs",
    "writing_form.rs",
    "writing_export.rs",
    "writing_image.rs",
    "pdf_navigator.rs",
    "sheet.rs", "sheet_linux.rs",
    "paper_bib.rs", "paper_bibtex.rs", "paper_hayagriva.rs",
    "paper_citations.rs",
    "paper_lint.rs",
    "paper_profile.rs",
    "paper_quotes.rs",
    "paper_number.rs", "paper_boundary.rs",
    "paper_claims.rs",
    "molecule_source.rs",
    "paper_table.rs", "paper_cells.rs", "paper_links.rs", "paper_compare.rs", "paper_evidence.rs",
    "paper.rs", "paper_mapping.rs", "paper_packages.rs", "paper_pdf.rs", "paper_project.rs", "paper_paths.rs", "paper_fonts.rs", "paper_scan.rs", "paper_compile.rs", "paper_reader.rs", "paper_ui.rs",
    "typst_preview.rs", "preview_controls.rs", "draft_recovery.rs", "typst_tools.rs", "chemistry.rs", "research.rs", "research_windows.rs", "research_chemistry.rs", "research_inputs.rs", "tool_catalog.rs", "research_selection.rs", "research_ui.rs", "writing_portable.rs", "chemical_names.tsv", "updates.rs", "update_schedule.rs", "preview_root.rs", "preview_session.rs",
    "figures.rs", "manuscript.rs", "reference_view.rs", "preview_actions.rs", "pdf_edit.rs", "pdf_protocol.rs", "pdf_source.rs", "live_pages.rs",
    "live_layout.rs", "live_hit_test.rs", "live_cover.rs", "live_pages_tests.rs", "live_delta_tests.rs",
    "live_delta.rs", "live_glyphs.rs", "live_preview.rs", "live_render.rs", "live_transport.rs", "live_job.rs", "arrange.rs", "native_pdf.rs",
    "pdf_reader.rs", "pdf_save.rs", "compiler.rs", "saved_preview.rs", "document_files.rs", "writing_picker.rs", "writing_table.rs", "writing_library.rs", "writing_ui.rs", "writing_files.rs", "writing_assets.rs", "writing_native.rs", "compile_report.rs", "document_report.rs", "report_ui.rs", "tool_layout.rs", "preview_platform.rs", "desktop_bundle.rs", "desktop_updates.rs", "desktop_release.rs", "tinymist_tools.rs", "tinymist_portable.rs", "tinymist_data.rs", "tinymist_export.rs", "typst_dap.rs", "server_activity.rs",
)
# Untracked modules copied into the Zed checkout. Packaging and source
# verification must use the same list, including shared files in two crates.
RESEARCH_FILES = ("tools/rdkit_worker.py", *(
    "tools/research/" + name for name in ("portable.py", "portable.tsv", "common.py", "charts.py",
                                          "diagrams.py", "crystals.py", "spectra.py", "algebra.py")))
EDITOR_SOURCES = tuple(
    (f"crates/{crate}/src/{name}", f"src/{name}")
    for crate, names in (
        ("zed", PREVIEW_MODULES),
        ("cli", ("pdf_worker.rs", "pdf_render.rs", "pdf_locations.rs", "pdf_quality.rs", "pdf_engine.rs", "pdf_inspect.rs", "pdf_annotations.rs", "pdf_report.rs", "pdf_quotes.rs", "paper_boundary.rs")),
        ("settings_content", ("vez_settings.rs", "vez_folder.rs")),
        ("settings_ui", ("typst_features.rs", "project_settings.rs", "preview_options.rs", "pdf_export.rs", "setting_help.rs")),
        ("ui", ("vez_i18n.rs", "locale_ja.rs", "vez_folder.rs")),
        ("markdown", ("markdown_math.rs", "math_delimiters.rs", "math_raster.rs", "math_cache.rs")),
    )
    for name in names
) + tuple(("crates/zed/src/vez_research/" + Path(f).name, f) for f in RESEARCH_FILES)
EDITOR_MODULES = tuple(module for module, _ in EDITOR_SOURCES)
EDITOR_INPUTS = (*RESEARCH_FILES, "src", "Apply.ps1", "patches", "builder/patches.py", "builder/Build-Editor.ps1", "builder/DrawIcon.ps1",
                 "builder/sources.py", "builder/core.py", ".github/workflows/build.yml")
PACKAGE_INPUTS = ("core/src", "core/Cargo.toml", "core/Cargo.lock", "builder/Build-Cli.ps1", "builder/cli_notices.py",
                  "manager", "licenses", "builder/Build-Manager.ps1", "builder/ManagerVersion.ps1",
                  "builder/Package.py", "builder/Runtime.ps1", "builder/tinymist.json", "builder/Package.ps1")


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def verify_editor_sources(archive, root=ROOT):
    entries = set(archive.namelist())
    require(len(entries) == len(archive.infolist()), "Duplicate editor source")
    for module, source in EDITOR_SOURCES:
        name = "editor/" + module
        require(name in entries, "Missing editor source " + module)
        expected = (root / source).read_bytes().replace(b"\r\n", b"\n")
        require(archive.read(name).replace(b"\r\n", b"\n") == expected,
                f"Editor source mismatch: {module} vs {source}. Rebuild the editor.")


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def inputs(root, paths, seed):
    files = {}
    for name in paths:
        path = root / name
        require(path.exists(), "Missing build input " + name)
        for item in (path.rglob("*") if path.is_dir() else [path]):
            if item.is_relative_to(root / "manager/target"):
                continue
            if item.is_file():
                require(not item.is_symlink(), "Unexpected symlink " + name)
                files[item.relative_to(root).as_posix()] = sha(item)
    data = json.dumps([seed, files], sort_keys=True, separators=(",", ":")).encode()
    return hashlib.sha256(data).hexdigest()


def editor_key(version, commit, root=ROOT):
    require(re.fullmatch(r"\d+\.\d+\.\d+", version) and re.fullmatch("[a-f0-9]{40}", commit),
            "Bad upstream revision")
    return inputs(root, EDITOR_INPUTS, [TARGET, version, commit])


def package_key(key, root=ROOT):
    return inputs(root, PACKAGE_INPUTS, key)


def seal(directory, root=ROOT):
    path = directory / "BUILD.json"
    info = json.loads(path.read_text(encoding="utf-8-sig"))
    require(info["target"] == TARGET, "Unexpected target")
    info["coreKey"] = editor_key(info["version"], info["commit"], root)
    require(not (directory / OBSOLETE_LOADER).exists(), "Unexpected WebView2 loader")
    info["coreFiles"] = {name: sha(directory / name) for name in CORE}
    path.write_text(json.dumps(info, indent=2) + "\n", encoding="utf-8")


def compatible(info, key):
    files = info.get("coreFiles")
    return (info.get("target") == TARGET and info.get("coreKey") == key and
            isinstance(files, dict) and files.keys() == set(CORE) and
            all(isinstance(d, str) and re.fullmatch("[0-9a-f]{64}", d) for d in files.values()))


def verify(directory, info, root=ROOT):
    key = editor_key(info["version"], info["commit"], root)
    require(compatible(info, key), "Editor inputs changed. Rebuild the editor.")
    require(not (directory / OBSOLETE_LOADER).exists(), "Unexpected WebView2 loader")
    for name, digest in info["coreFiles"].items():
        path = directory / name
        require(not path.is_symlink() and sha(path) == digest, "Core checksum mismatch " + name)


def decide(version, commit, info, root=ROOT):
    key = editor_key(version, commit, root)
    if info.get("version") != version or info.get("commit") != commit or not compatible(info, key):
        return "build"
    if info.get("packageKey") == package_key(key, root):
        return "skip"
    return "reuse"


def api(path):
    return json.loads(subprocess.check_output(["gh", "api", f"repos/{REPO}/releases{path}"]))


def fetch(release, name, folder):
    tag = release["tag_name"]
    require(re.fullmatch(TAG, tag) and release["immutable"] and not release["draft"]
            and not release["prerelease"], "Untrusted release")
    assets = [a for a in release["assets"] if a["name"] == name]
    require(len(assets) == 1 and assets[0]["state"] == "uploaded", "Missing asset " + name)
    asset = assets[0]
    subprocess.run(["gh", "release", "download", tag, "--repo", REPO, "--dir", str(folder),
                    "--pattern", name], check=True)
    path = folder / name
    require(path.stat().st_size == asset["size"] and "sha256:" + sha(path) == asset["digest"],
            "GitHub release digest mismatch " + name)
    return path


def metadata(release, folder):
    info = json.loads(fetch(release, "BUILD.json", folder).read_text(encoding="utf-8-sig"))
    require(info["tag"] == release["tag_name"] and info["version"] == re.fullmatch(TAG, info["tag"])[1],
            "Release metadata mismatch")
    require(re.fullmatch("[0-9a-f]{40}", info["builderCommit"]), "Invalid builder")
    return info


def plan(version, commit, force):
    if force:
        return "build", ""
    latest = next((r for r in api("?per_page=100") if not r["draft"] and not r["prerelease"]), None)
    if not latest or not latest["tag_name"].startswith(f"v{version}-r") or not latest.get("immutable"):
        return "build", ""
    with tempfile.TemporaryDirectory() as name:
        info = metadata(latest, Path(name))
    route = decide(version, commit, info)
    return route, info["tag"] if route == "reuse" else ""


def pending_release(runs, current, now):
    # A scheduled run can sit behind a push in the build queue and start
    # before workflow_run has published the resulting binaries.
    for run in runs:
        if run["id"] == current:
            continue
        if run["path"] == ".github/workflows/publish.yml":
            if run["status"] != "completed":
                return True
        elif (run["path"] == ".github/workflows/build.yml"
              and run["event"] != "schedule" and run["conclusion"] == "success"
              and now - datetime.fromisoformat(run["updated_at"]) < timedelta(minutes=2)):
            return True
    return False


def scheduled_overlap():
    head = os.environ["GITHUB_SHA"]
    require(re.fullmatch("[a-f0-9]{40}", head), "Invalid workflow revision")
    runs = json.loads(subprocess.check_output([
        "gh", "api", f"repos/{REPO}/actions/runs?head_sha={head}&per_page=20"
    ]))["workflow_runs"]
    return pending_release(runs, int(os.environ["GITHUB_RUN_ID"]), datetime.now(timezone.utc))


def already_published(info):
    # Recheck inside the serialized publishing workflow. ZIP timestamps,
    # CI run IDs and tags differ even for identical build inputs.
    require(decide(info["version"], info["commit"], info) == "skip", "Inconsistent build inputs")
    route, _ = plan(info["version"], info["commit"], False)
    return route == "skip"


def extract(package, directory, info, root=ROOT):
    # Never unpack untrusted paths or copy back an old Manager/runtime.
    key = editor_key(info["version"], info["commit"], root)
    require(compatible(info, key), "Cannot reuse this release with the current editor sources")
    with zipfile.ZipFile(package) as z:
        require(len(z.namelist()) == len(set(z.namelist())), "Duplicate package entry")
        index = json.loads(z.read("package.json"))
        require(index["protocol"] == 1, "Unsupported package format")
        require(all(index[k] == info[k] for k in ("version", "tag", "commit")), "Package identity mismatch")
        for name, digest in info["coreFiles"].items():
            if name in SOURCES:
                continue
            require(index["files"][name] == digest, "Package mismatch " + name)
            path = directory / name
            path.parent.mkdir(exist_ok=True, parents=True)
            with z.open(name) as source, path.open("xb") as target:
                shutil.copyfileobj(source, target)
    verify(directory, info, root)


def restore(tag, directory):
    require(re.fullmatch(TAG, tag), "Invalid release tag")
    release = api("/tags/" + tag)
    require(release["tag_name"] == tag, "Release tag mismatch")
    directory.mkdir(parents=True, exist_ok=False)
    info = metadata(release, directory)
    # Reject stale build inputs before downloading the editor and source archives.
    require(compatible(info, editor_key(info["version"], info["commit"])), "Cannot reuse this release with the current editor sources")
    for name in SOURCES:
        fetch(release, name, directory)
    with tempfile.TemporaryDirectory() as tmp:
        extract(fetch(release, PACKAGE, Path(tmp)), directory, info)
    print("Verified editor and corresponding source archives from", tag)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="action", required=True)
    check = commands.add_parser("plan")
    check.add_argument("version")
    check.add_argument("commit")
    check.add_argument("--force", action="store_true")
    check.add_argument("--scheduled", action="store_true")
    commands.add_parser("check-publication")
    commands.add_parser("seal")
    commands.add_parser("modules").add_argument("--with-source", action="store_true")
    commands.add_parser("check-package")
    commands.add_parser("restore").add_argument("tag")
    args = parser.parse_args()
    stage = ROOT / "out/core"
    if args.action == "modules":
        if args.with_source:
            print(json.dumps(dict(EDITOR_SOURCES)))
        else:
            print(*EDITOR_MODULES, sep="\n")
    elif args.action == "seal":
        seal(stage)
    elif args.action == "restore":
        restore(args.tag, stage)
    elif args.action == "check-publication":
        info = json.loads((ROOT / "out/release/BUILD.json").read_text(encoding="utf-8-sig"))
        duplicate = already_published(info)
        print("Already published:", duplicate)
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
            print("publish=" + ("false" if duplicate else "true"), file=output)
    elif args.action == "check-package":
        published = ROOT / "out/release"
        info = json.loads((published / "BUILD.json").read_text(encoding="utf-8"))
        require(decide(info["version"], info["commit"], info) == "skip", "Inconsistent build inputs")
        with tempfile.TemporaryDirectory() as name:
            for archive in SOURCES:
                shutil.copyfile(published / archive, Path(name) / archive)
            extract(published / PACKAGE, Path(name), info)
        print("Package passed editor recovery test")
    else:
        if args.scheduled and not args.force and scheduled_overlap():
            route, tag = "skip", ""
        else:
            route, tag = plan(args.version, args.commit, args.force)
        print("Editor decision:", route, tag)
        if route == "reuse":
            Path("reuse.txt").write_text(tag + "\n", encoding="utf-8")
        if "GITHUB_OUTPUT" in os.environ:
            with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
                output.write(f"route={route}\nrelease={tag}\n")
