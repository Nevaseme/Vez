# SPDX-License-Identifier: GPL-3.0-or-later
"""Apply Vez's changes only to a fresh, disposable Zed checkout."""
from pathlib import Path
import os
import subprocess
import sys

BASE = "3b41dc26161f439597e42a189131869c46775d8c"
ROOT = Path(__file__).resolve().parents[1]


def apply(source, directory, *, fetch=False):
    def git(*args, check=True):
        return subprocess.run(["git", "-C", str(source), *args], check=check,
                              text=True, capture_output=True, encoding="utf-8", errors="replace")

    if git("status", "--porcelain", "--untracked-files=no").stdout:
        raise ValueError("Apply patches to a clean Zed checkout")
    patches = [str(p.resolve()) for p in sorted(directory.glob("*.patch"))]
    if not patches:
        raise ValueError("Missing patch set")
    # Check the entire series before writing anything. The index tracks the
    # applied tree, so the source archive can enumerate changes against HEAD.
    args = ["apply", "--index", "--whitespace=nowarn"]
    check = git(*args, "--check", *patches, check=False)
    if check.returncode:
        if git("cat-file", "-e", BASE+"^{commit}", check=False).returncode and fetch:
            git("fetch", "--no-tags", "--depth=1", "https://github.com/zed-industries/zed.git", BASE)
        args.append("--3way")
        # A three-way check alone can succeed even when a merge conflicts.
        print("Checking changes against the original Zed blobs.", file=sys.stderr)
    result = git(*args, *patches, check=False)
    conflicts = git("ls-files", "-u").stdout
    if result.returncode or conflicts or git("diff", "--cached", "--quiet", check=False).returncode != 1:
        raise ValueError("Zed integration failed. Review these hunks before building.\n"
                         + check.stderr + result.stderr + conflicts)
    return "--3way" in args


if __name__ == "__main__":
    checkout = Path(sys.argv[1]).resolve()
    if not (checkout.is_relative_to((ROOT / ".build").resolve())
            and (checkout / ".git").is_dir() and (checkout / "crates/zed").is_dir()):
        raise ValueError("Expected an isolated Zed checkout under .build")
    apply(checkout, ROOT / "patches", fetch=os.getenv("GITHUB_ACTIONS") == "true")
