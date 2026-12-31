# SPDX-License-Identifier: GPL-3.0-or-later
"""Select CI suites from the pushed range. Unknown inputs run all suites."""
import os
from pathlib import Path
import re
import subprocess

JOBS = ("test", "standalone", "research", "desktop")
ALL = frozenset(JOBS)


def suites(paths):
    selected = set()
    for path in paths:
        if path.startswith(("core/", "src/paper")) or path in {
            "src/compiler.rs", "src/research_inputs.rs", "src/desktop_bundle.rs", "builder/cli_notices.py", "builder/package_cli.py",
            "licenses/typst-zed-LICENSE.txt", "licenses/tinymist-LICENSE.txt",
            "licenses/roman-numerals-rs-LICENSE.txt", "docs/commands.ja.md", "docs/commands.md",
            "tests/paper_bench.py", "docs/skills/vez-manuscript/SKILL.md", "LICENSE",
        }:
            selected.add("standalone")
            if path in {"docs/skills/vez-manuscript/SKILL.md", "builder/cli_notices.py"}:
                selected.add("desktop")
            if not path.startswith("src/"):
                continue
        if path.startswith("src/"):
            selected.update(("test", "desktop"))
        elif path.startswith(("tools/research/", "tools/rdkit_worker.py")):
            # These sources are embedded in the editor by Apply.ps1.
            selected.update(("test", "research", "desktop"))
        elif path == "tests/portable_research.py":
            selected.add("research")
        elif path in ("builder/Runtime.ps1", "builder/tinymist.json", "tests/portable/tinymist.py"):
            selected.update(("test", "standalone", "desktop"))
        elif path.startswith(("tests/portable/", "adapters/")):
            selected.add("test")
        elif path.startswith("patches/") or path in {
            "Apply.ps1", "builder/core.py", "builder/patches.py", "builder/desktop_trial.py",
            "builder/sources.py", "builder/vez.png", "builder/register-desktop.sh", "builder/package_desktop.py", "manager/Cargo.toml",
            "tests/test_desktop_trial.py", "tests/evidence_cli.py", "manager/typst-index.inc", "manager/example.typ",
            "docs/desktop-trial.ja.md",
        }:
            selected.update(("test", "desktop"))
        elif path.startswith("docs/") or path in ("README.md", "README.ja.md"):
            continue
        else:
            return ALL
    return selected or ALL


def changed(before):
    if not re.fullmatch("[0-9a-f]{40}", before) or before == "0" * 40:
        return None
    try:
        # A shallow checkout may lack the base of a multi-commit push.
        # Never guess the range from HEAD^ or ignore a rename's old path.
        names = subprocess.check_output(
            ["git", "diff", "--name-only", "-z", "--no-renames", before, "HEAD", "--"]
        )
    except subprocess.CalledProcessError:
        return None
    return os.fsdecode(names).rstrip("\0").split("\0") if names else None


def main():
    paths = changed(os.environ.get("BEFORE", "")) if os.environ.get("GITHUB_EVENT_NAME") == "push" else None
    selected = suites(paths) if paths else ALL
    print("Selected suites:", ", ".join(sorted(selected)))
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as out:
        for job in JOBS:
            print(f"{job}={str(job in selected).lower()}", file=out)


if __name__ == "__main__":
    main()
