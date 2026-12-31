# SPDX-License-Identifier: GPL-3.0-or-later
from datetime import datetime, timezone
import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "builder"))
import core
import patches

VERSION = "1.33.0"
COMMIT = "a" * 40
TAG = "v1.33.0-r123"


class Integration(unittest.TestCase):
    def test_context_drift_and_conflicting_edits(self):
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp) / "checkout"
            src.mkdir()
            def git(*args):
                return subprocess.check_output(["git","-C",str(src), "-c","user.name=Test",
                    "-c","user.email=test@example.org","-c","core.autocrlf=false", "-c","commit.gpgsign=false", *args])
            git("init","-q")
            code = src / "target.rs"
            original = "a\nb\nc\nd\ne\nf\ng\n"
            code.write_bytes(original.encode())
            git("add","target.rs")
            git("commit","-qm","Base")
            code.write_bytes(original.replace("d","ours").encode())
            (Path(tmp) / "test.patch").write_bytes(git("diff","--full-index"))
            with self.assertRaises(ValueError):
                patches.apply(src,Path(tmp))
            series = [Path(tmp) / "test.patch"]
            self.assertEqual(patches.upstream_changes(src, series), [])
            upstream = original.replace("b","upstream")
            code.write_bytes(upstream.encode())
            git("commit","-qam","Upstream")
            self.assertEqual(patches.upstream_changes(src, series), [("test.patch", "target.rs")])
            self.assertTrue(patches.apply(src,Path(tmp)))
            self.assertEqual(code.read_text(),upstream.replace("d","ours"))
            code.write_bytes(upstream.replace("d","conflict").encode())
            git("commit","-qam","Conflict")
            with self.assertRaisesRegex(ValueError,"integration failed"):
                patches.apply(src,Path(tmp))


    def test_clean_application_still_reports_upstream_drift(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            def git(*args):
                return subprocess.check_output(["git", "-C", tmp, "-c", "user.name=Test",
                    "-c", "user.email=test@example.org", "-c", "core.autocrlf=false",
                    "-c", "commit.gpgsign=false", *args])
            git("init", "-q")
            path = root / "example.rs"
            base = "first\n" + "line\n"*12 + "old\n"
            path.write_bytes(base.encode())
            git("add", "example.rs")
            git("commit", "-qm", "Base")
            path.write_bytes(base.replace("old", "new").encode())
            patch = root / "change.patch"
            patch.write_bytes(git("diff", "--full-index"))
            path.write_bytes(base.replace("first", "other").encode())
            git("commit", "-qam", "Unrelated upstream change")
            self.assertEqual(patches.upstream_changes(root, [patch]), [(patch.name, path.name)])
            self.assertFalse(patches.apply(root, root))
            self.assertTrue(path.read_text().endswith("new\n"))


class PreviewDispatch(unittest.TestCase):
    def test_workspace_tools_do_not_reenter_preview(self):
        # Context<Preview>::defer_in leases Preview again, so a workspace
        # command that reads or updates the current preview will panic.
        source = (core.ROOT / "src/preview_controls.rs").read_text(encoding="utf-8")
        dispatch = source.split("fn tool(", 1)[1].split("fn tools(", 1)[0]
        self.assertNotIn(".defer_in(", dispatch, "workspace tools must run outside Preview::update")
        self.assertIn("win.defer(cx,", dispatch)
        deferred = dispatch.split("win.defer(cx,", 1)[1]
        for call in ("writing_command(", "run_editor_tool(", "choose_document("):
            self.assertIn(call, deferred)


class SourceBundle(unittest.TestCase):
    def test_tinymist_pins_match_distribution_and_notice(self):
        manifest = "builder/tinymist.json"
        self.assertIn(manifest, core.PACKAGE_INPUTS)
        pins = json.loads((core.ROOT / manifest).read_text(encoding="utf-8"))
        version = pins["version"]
        self.assertRegex(version, r"^\d+\.\d+\.\d+$")
        self.assertIn(f"Tinymist {version}:", (core.ROOT / "licenses/DEPENDENCIES-NOTICE.txt").read_text(encoding="utf-8"))
        self.assertEqual(set(pins["archives"]), {"x86_64-unknown-linux-gnu", "x86_64-apple-darwin", "aarch64-apple-darwin"})
        for digest in [pins["windows_zip"], pins["windows_exe"], *pins["archives"].values()]:
            self.assertRegex(digest, "^[0-9a-f]{64}$")

    def check_bundle(self, sources, skip=None, change=None):
        data = io.BytesIO()
        with zipfile.ZipFile(data, "w") as z:
            for module, source in sources:
                if module != skip:
                    content = (core.ROOT / source).read_bytes().replace(b"\r\n", b"\n")
                    z.writestr("editor/" + module, b"changed" if module == change else content.replace(b"\n", b"\r\n"))
        with zipfile.ZipFile(data) as z:
            core.verify_editor_sources(z)

    def test_module_list(self):
        copied = subprocess.check_output(
            [sys.executable, str(core.ROOT / "builder/core.py"), "modules"], text=True
        ).splitlines()
        self.assertCountEqual(copied, core.EDITOR_MODULES)
        self.assertEqual(len(copied), len(set(copied)))

    def test_editor_source_bundle(self):
        # Use the manifest consumed by Apply.ps1 and the verifier used by Package.py.
        sources = json.loads(subprocess.check_output(
            [sys.executable, str(core.ROOT / "builder/core.py"), "modules", "--with-source"]
        ))
        self.assertCountEqual(sources.keys(), core.EDITOR_MODULES)
        self.assertEqual(set(sources.values()), set(core.RESEARCH_FILES) | {"src/chemical_names.tsv"} |
                         {"src/" + p.name for p in (core.ROOT / "src").glob("*.rs")})
        for module, source in sources.items():
            self.assertEqual(Path(module).name, Path(source).name)
        self.check_bundle(sources.items())

    def test_reject_missing_or_mismatched_sources(self):
        for name in ("typst_preview.rs", "writing_formula.rs", "vez_research/portable.tsv"):
            with self.subTest(name=name):
                target = "crates/zed/src/" + name
                with self.assertRaisesRegex(ValueError, "Missing.*" + name):
                    self.check_bundle(core.EDITOR_SOURCES, skip=target)
                with self.assertRaisesRegex(ValueError, "mismatch.*" + name):
                    self.check_bundle(core.EDITOR_SOURCES, change=target)


class Routing(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.root = self.base / "checkout"
        for name in core.EDITOR_INPUTS + core.PACKAGE_INPUTS:
            src, dst = core.ROOT / name, self.root / name
            dst.parent.mkdir(parents=True, exist_ok=True)
            if src.is_dir():
                shutil.copytree(src, dst, dirs_exist_ok=True)
            else:
                shutil.copyfile(src, dst)
        self.stage = self.base / "stage"
        for name in core.CORE:
            path = self.stage / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(name)
        self.manifest = self.stage / "BUILD.json"
        self.manifest.write_text(json.dumps(dict(version=VERSION, commit=COMMIT, target=core.TARGET)))
        core.seal(self.stage, self.root)
        self.info = json.loads(self.manifest.read_text())
        self.info.update(tag=TAG, builderCommit="b" * 40,
                         packageKey=core.package_key(self.info["coreKey"], self.root))

    def route(self):
        return core.decide(VERSION, COMMIT, self.info, self.root)

    def test_schedule_during_publication(self):
        now = datetime(2026, 1, 1, 12, 0, tzinfo=timezone.utc)
        run = dict(id=1, event="push", path=".github/workflows/build.yml",
                   updated_at="2026-01-01T11:59:40Z", status="completed", conclusion="success")
        pending = lambda **fields: core.pending_release([run | fields], 2, now)
        self.assertTrue(pending())
        self.assertFalse(pending(id=2))
        self.assertFalse(pending(event="schedule"))
        self.assertFalse(pending(conclusion="failure"))
        self.assertFalse(pending(updated_at="2026-01-01T11:55:00Z"))
        self.assertTrue(pending(path=".github/workflows/publish.yml", status="in_progress"))
        self.assertFalse(pending(path=".github/workflows/publish.yml", status="completed"))

    def test_skip(self):
        for name in ["README.md", "docs/features.ja.md", "tests/manual.py"]:
            path = self.root / name
            path.parent.mkdir(exist_ok=True)
            path.write_text("docs")
        self.assertEqual(self.route(), "skip")

    def test_changes(self):
        for mode, names in (
            ("reuse", ("manager/Cargo.toml", "manager/Cargo.lock", "manager/src/console.rs",
                       "manager/src/installation.rs", "manager/Manager.cs", "manager/Maintenance.cs", "builder/Package.py",
                       "manager/Manager.manifest", "manager/SetupForm.cs", "manager/Explorer.cs")),
            ("build", ("src/typst_preview.rs", "patches/markdown.patch", "src/new.inc",
                       "Apply.ps1", "builder/patches.py", "builder/Build-Editor.ps1", ".github/workflows/build.yml")),
        ):
            for name in names:
                with self.subTest(name=name):
                    path = self.root / name
                    original = path.read_bytes() if path.exists() else None
                    path.write_bytes(b"changed")
                    self.assertEqual(self.route(), mode)
                    if original is None:
                        path.unlink()
                    else:
                        path.write_bytes(original)

    def test_new_or_unknown_editor(self):
        for changes in ({"version": "1.34.0"}, {"commit": "c"*40}, {"target": "other"},
                        {"coreKey": None}, {"coreFiles": {}}, {"coreFiles": {"../Zed.exe": "0"*64}}):
            with self.subTest(changes=changes):
                self.assertEqual(core.decide(VERSION, COMMIT, self.info | changes, self.root), "build")
        self.assertEqual(core.plan(VERSION, COMMIT, True), ("build", ""))
        with patch.object(core, "api", return_value=[dict(tag_name=TAG, draft=False,
                                                        prerelease=False, immutable=False)]):
            self.assertEqual(core.plan(VERSION, COMMIT, False), ("build", ""))

    def test_reject_webview_editor(self):
        (self.stage / core.OBSOLETE_LOADER).write_bytes(b"loader")
        with self.assertRaisesRegex(ValueError, "WebView2"):
            core.verify(self.stage, self.info, self.root)
        with self.assertRaisesRegex(ValueError, "WebView2"):
            core.seal(self.stage, self.root)
        self.info["coreFiles"][core.OBSOLETE_LOADER] = "0" * 64
        self.assertEqual(self.route(), "build")

    def test_release(self):
        # Use the real plan, download checks and restore with an offline gh substitute.
        self.manifest.write_text(json.dumps(self.info))
        index = {k: self.info[k] for k in ("version", "tag", "commit")}
        index.update(protocol=1, files=self.info["coreFiles"])
        with zipfile.ZipFile(self.stage / core.PACKAGE, "w") as z:
            z.writestr("package.json", json.dumps(index))
            for name in core.CORE:
                if name not in core.SOURCES:
                    z.write(self.stage / name, name)
            z.writestr("app/unused.exe", b"unused")
            z.writestr("../unexpected", b"ignored")
        assets = []
        for name in ("BUILD.json", core.PACKAGE, *core.SOURCES):
            path = self.stage / name
            assets.append(dict(name=name, size=path.stat().st_size, state="uploaded",
                               digest="sha256:" + core.sha(path)))
        release = dict(tag_name=TAG, draft=False, prerelease=False, immutable=True, assets=assets)

        def download(cmd, check):
            self.assertTrue(check)
            self.assertEqual(cmd[:4], ["gh", "release", "download", TAG])
            shutil.copyfile(self.stage / cmd[-1], Path(cmd[cmd.index("--dir")+1]) / cmd[-1])

        def api(path):
            return [release] if path.startswith("?") else release

        with patch.object(core, "api", api), patch.object(core.subprocess, "run", download):
            self.assertEqual(core.plan(VERSION, COMMIT, False), ("skip", ""))
            candidate = self.info | {"tag": "v1.33.0-r999", "builderCommit": "d"*40}
            self.assertTrue(core.already_published(candidate))
            with patch.object(core, "plan", return_value=("reuse", TAG)):
                self.assertFalse(core.already_published(candidate))
            with self.assertRaisesRegex(ValueError, "Inconsistent"):
                core.already_published(candidate | {"packageKey": "0"*64})
            with patch.object(core, "package_key", return_value="c"*64):
                self.assertEqual(core.plan(VERSION, COMMIT, False), ("reuse", TAG))
            dest = self.base / "restored"
            core.restore(TAG, dest)
            self.assertEqual({p.relative_to(dest).as_posix() for p in dest.rglob("*") if p.is_file()},
                             set(core.CORE) | {"BUILD.json"})
            self.assertFalse((self.base / "unexpected").exists())
            for name in ("app/Zed.exe", *core.SOURCES):
                path = dest / name
                path.write_bytes(b"damaged")
                with self.assertRaisesRegex(ValueError, "checksum"):
                    core.verify(dest, self.info)
                shutil.copyfile(self.stage / name, path)
            assets[1]["digest"] = "sha256:" + "0"*64
            with self.assertRaisesRegex(ValueError, "digest"):
                core.restore(TAG, self.base / "bad")


if __name__ == "__main__":
    unittest.main()
