# SPDX-License-Identifier: GPL-3.0-or-later
import fnmatch
import os
import shlex
from pathlib import Path
import re
import sys
import tomllib
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "builder"))
import portable_ci as ci
import core


class Suites(unittest.TestCase):
    def test_cli_and_tests_only_skip_unrelated_builds(self):
        self.assertEqual(ci.suites(["core/src/main.rs", "docs/build.md"]), {"standalone"})
        self.assertEqual(ci.suites(["tests/portable/lib.rs"]), {"test"})
        self.assertEqual(ci.suites(["adapters/writing/lib.rs", "adapters/pdf/Cargo.toml"]), {"test"})
        self.assertEqual(ci.suites(["tests/portable_research.py"]), {"research"})
        self.assertEqual(ci.suites(["tests/paper_bench.py", "tests/portable/Cargo.lock"]),
                         {"standalone", "test"})

    def test_shared_sources_and_runtime_changes(self):
        for _, path in core.EDITOR_SOURCES:
            self.assertIn("desktop", ci.suites([path]), path)
        for path in core.RESEARCH_FILES:
            self.assertIn("research", ci.suites([path]), path)
        workflow = (ROOT / ".github/workflows/portable.yml").read_text(encoding="utf-8")
        archive = next(line for line in workflow.splitlines() if "git archive " in line and "vez-cli-source.zip" in line)
        paths = shlex.split(archive.split(" HEAD ", 1)[1])
        for file in (ROOT / "core").glob("**/*.rs"):
            if "target" in file.parts:
                continue
            for name in re.findall(r'\.\./\.\./(src/[^"]+)', file.read_text(encoding="utf-8")):
                self.assertIn("standalone", ci.suites([name]), name)
                self.assertTrue(any(fnmatch.fnmatchcase(name, pattern) for pattern in paths), name)
        for path in ("src/paper.rs", "src/compiler.rs", "builder/tinymist.json", "tests/portable/tinymist.py"):
            self.assertEqual(ci.suites([path]), {"desktop", "test", "standalone"})
        self.assertEqual(ci.suites(["patches/workspace.patch", "core/Cargo.toml"]),
                         {"desktop", "test", "standalone"})

    def test_adapter_suite_builds_without_the_editor(self):
        with (ROOT / "adapters/Cargo.lock").open("rb") as lock:
            packages = {pkg["name"] for pkg in tomllib.load(lock)["package"]}
        self.assertTrue({"vez-writing", "vez-pdf"} <= packages)
        self.assertFalse(packages & {"gpui", "gpui_platform", "editor", "zed"})
        workflow = (ROOT / ".github/workflows/portable.yml").read_text(encoding="utf-8")
        self.assertIn('"adapters/**"', workflow)
        command = next(line for line in workflow.splitlines()
                       if "cargo test" in line and "adapters/Cargo.toml" in line)
        self.assertTrue({"--locked", "--workspace", "--all-features"} <= set(shlex.split(command)))

    def test_fallback_and_renames(self):
        for paths in ([], ["unknown"], [".github/workflows/portable.yml"], ["builder/portable_ci.py"]):
            self.assertEqual(ci.suites(paths), ci.ALL)
        with patch.object(ci.subprocess, "check_output", return_value=b"src/old.rs\0core/new.rs\0") as diff:
            self.assertIsNone(ci.changed(""))
            self.assertIsNone(ci.changed("0" * 40))
            self.assertIsNone(ci.changed("--help"))
            diff.assert_not_called()
            self.assertIn("desktop", ci.suites(ci.changed("a" * 40)))
            self.assertIn("--no-renames", diff.call_args.args[0])
            diff.side_effect = ci.subprocess.CalledProcessError(128, "git")
            self.assertIsNone(ci.changed("b" * 40))

    def test_manual_run_forces_all_suites(self):
        import tempfile
        with tempfile.TemporaryDirectory() as tmp:
            result = Path(tmp) / "out"
            with patch.dict(os.environ, GITHUB_EVENT_NAME="workflow_dispatch", GITHUB_OUTPUT=str(result)):
                ci.main()
            self.assertEqual(set(result.read_text().splitlines()), {job+"=true" for job in ci.JOBS})


if __name__ == "__main__":
    unittest.main()
