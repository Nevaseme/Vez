# SPDX-License-Identifier: GPL-3.0-or-later
"""Offline structure checks. Actual native processes are exercised by the packager."""
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "builder"))
import desktop_trial as trial
import package_desktop as desktop
import plistlib


def fixture(*names):
    data = io.BytesIO()
    with tarfile.open(mode="w:gz", fileobj=data) as archive:
        for name in names:
            item = tarfile.TarInfo(name)
            item.size = 1
            archive.addfile(item, io.BytesIO(b"x"))
    return data.getvalue()


def sha(data):
    return hashlib.sha256(data).hexdigest()


class DesktopTrial(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="Vez trial ")
        self.addCleanup(tmp.cleanup)
        self.root = root = Path(tmp.name).resolve()
        for name in ("target/release/zed", "target/release/cli", "target/release/vez-pdf",
                     "target/release/unrelated", "core/vez", "tinymist", "LICENSE-APACHE", "LICENSE-GPL",
                     "Cargo.lock", "crates/zed/RELEASE_CHANNEL", "assets/fonts/test/OFL.txt"):
            file = root / name
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_bytes(b"dev\n")
        (root / "core/vez").write_bytes(b"rust cli")
        self.typst = fixture("./extension.wasm", "./extension.toml", "./grammars/typst.wasm",
                             "./languages/typst/config.toml")

    def prepare(self, target, library):
        data = fixture("lib/" + library, "LICENSE", "licenses/pdfium.txt", "include/ignore.h")
        with patch.object(trial, "TYPST_SHA", sha(self.typst)), patch.dict(
            trial.PDFIUM, {target: (trial.PDFIUM[target][0], sha(data))}
        ):
            return trial.payload(self.root, self.root / "core/vez", self.root / "tinymist",
                                 self.typst, data, target)

    def test_native_layout(self):
        for target in trial.PDFIUM:
            with self.subTest(target=target):
                library = "libpdfium.dylib" if target[0] == "Darwin" else "libpdfium.so"
                files, build = self.prepare(target, library)
                path = self.root / (build["target"] + ".tar.gz")
                trial.pack(path, "trial", files, build)
                with tarfile.open(path) as archive:
                    def read(name):
                        return archive.extractfile("trial/" + name).read()
                    manifest = json.loads(read("BUILD.json"))
                    self.assertEqual(manifest["purpose"], "private-trial")
                    self.assertEqual(set(manifest["sha256"]), trial.EXECUTABLES)
                    for name in trial.EXECUTABLES:
                        self.assertEqual(sha(read(name)), manifest["sha256"][name])
                        self.assertEqual(archive.getmember("trial/" + name).mode, 0o755)
                    self.assertEqual(read("app/" + library), b"x")
                    self.assertEqual(read("app/vez"), b"rust cli")
                    self.assertNotEqual(read("app/cli"), read("app/vez"))
                    self.assertEqual(read("licenses/pdfium/licenses/pdfium.txt"), b"x")
                    self.assertEqual(read("licenses/fonts/test/OFL.txt"), b"dev\n")
                    self.assertEqual(read("profile/extensions/installed/typst/extension.wasm"), b"x")
                    self.assertEqual(archive.getmember("trial/profile").mode, 0o700)
                    self.assertNotIn(str(self.root).encode(), read("BUILD.json"))
                    self.assertFalse(any("unrelated" in name or "ignore.h" in name for name in archive.getnames()))
                    settings = json.loads(read("profile/config/settings.json"))
                    self.assertFalse(settings["auto_update"])
                    keys = json.loads(read("profile/config/keymap.json"))
                    self.assertEqual(keys[0]["bindings"]["f8"], "typst::OpenPreviewToTheSide")

    def test_read_only_desktop_packages(self):
        for target in trial.PDFIUM:
            with self.subTest(target=target):
                mac = target[0] == "Darwin"
                lib = "libpdfium.dylib" if mac else "libpdfium.so"
                files, build = self.prepare(target, lib)
                product, folder, programs, resources = desktop.locations(target)
                names = desktop.layout(target, files, build, b"notices")
                root = self.root / product / folder
                root.parent.mkdir()
                desktop.stage(root, target, names)
                self.assertEqual((root / programs / "vez").read_bytes(), b"rust cli")
                for name in (*desktop.PROGRAMS, lib):
                    self.assertTrue((root / programs / name).is_file(), name)
                self.assertFalse((root / "profile").exists())
                self.assertTrue((root / resources / "profile/extensions/installed/typst/extension.wasm").is_file())
                data = json.loads((root / resources / "desktop.json").read_bytes())
                self.assertEqual(data["format"], "vez-desktop/1")
                self.assertEqual(data["version"], desktop.version())
                self.assertNotIn(str(self.root).encode(), (root / resources / "BUILD.json").read_bytes())
                if mac:
                    info = plistlib.loads((root / "Contents/Info.plist").read_bytes())
                    self.assertEqual(info["CFBundleIdentifier"], desktop.BUNDLE_ID)
                    self.assertEqual(info["CFBundleExecutable"], "zed")
                    self.assertEqual(info["CFBundleShortVersionString"], data["version"])
                else:
                    self.assertEqual(product, "Vez-linux-x86_64")
                    self.assertTrue((root / "register-desktop.sh").is_file())

    @unittest.skipUnless(sys.platform.startswith("linux"), "Linux desktop registration")
    def test_registration_preserves_other_launchers_and_settings(self):
        target = ("Linux", "x86_64")
        files, build = self.prepare(target, "libpdfium.so")
        root = self.root / "試験 50% (Vez)"
        other = self.root / "Vez updated"
        for bundle in (root, other):
            desktop.stage(bundle, target, desktop.layout(target, files, build, b"notices"))
        home = self.root / "test home"
        data = home / "data"
        folder = data / "applications"
        entry = folder / (desktop.BUNDLE_ID + ".desktop")

        def run(*args, bundle=root, ok=True, xdg=data):
            result = subprocess.run([bundle / "register-desktop.sh", *args],
                                    cwd=self.root, timeout=10, capture_output=True,
                                    env={"PATH": "/usr/bin:/bin", "HOME": str(home),
                                         "XDG_DATA_HOME": str(xdg)})
            self.assertEqual(result.returncode == 0, ok, result.stderr)

        run("--uninstall")
        run("--invalid", ok=False)
        run("--install", "--uninstall", ok=False)
        run("--install", xdg="relative", ok=False)
        self.assertFalse(home.exists())
        default_entry = home / ".local/share/applications" / entry.name
        run("--install", xdg="")
        self.assertTrue(default_entry.exists())
        run("--uninstall", xdg="")
        self.assertFalse(default_entry.exists())
        run()
        original = entry.read_text(encoding="utf-8")
        self.assertIn('Exec="' + str(root).replace("%", "%%") + '/bin/zed" %F\n', original)
        self.assertIn("Icon=" + str(root / "share/vez/vez.png") + "\n", original)
        run("--install")
        self.assertEqual(entry.read_text(encoding="utf-8"), original)
        run("--install", bundle=other)
        updated = entry.read_bytes()
        self.assertNotEqual(updated, original.encode())
        run("--uninstall", ok=False)
        self.assertEqual(entry.read_bytes(), updated)
        run("--uninstall", bundle=other)
        run("--uninstall", bundle=other)
        self.assertFalse(entry.exists())
        for text in ("unrelated\n", original + "Name[ja]=原稿\n"):
            entry.write_text(text, encoding="utf-8")
            for action in ("--install", "--uninstall"):
                run(action, ok=False)
                self.assertEqual(entry.read_text(encoding="utf-8"), text)
        entry.unlink()
        foreign = home / "other.desktop"
        foreign.write_text(original, encoding="utf-8")
        entry.symlink_to(foreign)
        for action in ("--install", "--uninstall"):
            run(action, ok=False)
            self.assertTrue(entry.is_symlink())
            self.assertEqual(foreign.read_text(encoding="utf-8"), original)
        self.assertEqual(list(folder.iterdir()), [entry])
        entry.unlink()
        folder.rmdir()
        folder.symlink_to(home, target_is_directory=True)
        run("--install", ok=False)
        self.assertFalse(entry.exists())

    def test_desktop_package_rejects_path_traversal(self):
        target = ("Linux", "x86_64")
        with self.assertRaisesRegex(ValueError, "Invalid desktop"):
            desktop.stage(self.root / "bad", target, {"../outside": b"no"})
        self.assertFalse((self.root / "outside").exists())

    def test_bad_inputs(self):
        with self.assertRaisesRegex(ValueError, "checksum"):
            list(trial.members(self.typst, "0" * 64))
        for data in (fixture("../escape"), fixture("/escape"), fixture("a", "a")):
            with self.assertRaisesRegex(ValueError, "archive member"):
                list(trial.members(data, sha(data)))
        with self.assertRaisesRegex(ValueError, "Missing trial component"):
            self.prepare(("Linux", "x86_64"), "libpdfium.dylib")

    def test_cli_smoke_contract(self):
        exe = self.root / "app/vez"
        project = self.root / "test project"
        calls = []
        pages = 1

        def run(binary, action, path, *options):
            self.assertEqual(binary, exe)
            self.assertEqual(options[-1], "--json")
            self.assertNotIn("--tinymist", options)
            self.assertEqual(path.parent, project)
            calls.append(action)
            if action != "inspect":
                self.assertEqual(options[:2], ("--root", project))
            else:
                self.assertIn("--layout", options)
                self.assertEqual(path.read_bytes(), b"%PDF-test")
            if action == "compile":
                options[options.index("-o") + 1].write_bytes(b"%PDF-test")
            if action in ("check", "compile"):
                return trial.encoded({"coverage": {"compile": "checked", "layout": "checked", "profile": "checked"},
                                      "rules": "manuscript/4", "pages": 1, "success": True, "diagnostics": []})
            return trial.encoded({"result": {"headings": [{"title": "Trial"}], "pages": pages, "characters": 5,
                                             "entries": [{"key": "a/b", "used": True,
                                                          "citations": [{"context": {"headingPath": ["Trial"]}}]},
                                                         {"key": "unused", "used": False}]}})

        trial.cli_smoke(exe, project, run)
        self.assertEqual(calls, ["check", "compile", "outline", "refs", "inspect", "stats"])
        pages = 0
        project = self.root / "failure"
        with self.assertRaisesRegex(ValueError, "app/vez inspect"):
            trial.cli_smoke(exe, project, run)

    @unittest.skipUnless(os.name == "posix", "Requires POSIX execution")
    def test_launcher_isolates_profile_and_passes_paths_verbatim(self):
        files, _ = self.prepare(("Linux", "x86_64"), "libpdfium.so")
        for name in ("vez", "runtime/tinymist", "app/zed", "profile/extensions/installed/typst/extension.wasm"):
            dest = self.root / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(files[name] if isinstance(files[name], bytes) else
                             b'#!/bin/sh\nprintf "%s\\n" "$HOME" "$@"\n')
            dest.chmod(0o755)
        profile = self.root / "profile"
        values = ["--user-data-dir", "another", "章 1.typ"]
        output = subprocess.check_output([self.root / "vez", *values], text=True)
        self.assertEqual(output.splitlines(), [str(profile / "home"), "--user-data-dir",
                                               str(profile), "--", *values])
        (profile / "config").symlink_to(self.root, target_is_directory=True)
        self.assertNotEqual(subprocess.run([self.root / "vez"], capture_output=True).returncode, 0)


if __name__ == "__main__":
    unittest.main()
