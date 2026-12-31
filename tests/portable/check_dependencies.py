# SPDX-License-Identifier: GPL-3.0-or-later
"""Compare the preview tests with the actual manifests after applying Vez."""
from pathlib import Path
import sys
import tomllib


def manifest(folder):
    with (folder / "Cargo.toml").open("rb") as stream:
        return tomllib.load(stream)


def check(zed):
    portable = manifest(Path(__file__).parent)
    tests = portable["dependencies"]
    markdown = manifest(zed / "crates/markdown")["dependencies"]
    cli = manifest(zed / "crates/cli")["dependencies"]
    targets = manifest(zed / "crates/zed")["target"]
    editor = targets["cfg(any(windows, unix))"]["dependencies"]
    for system, keys in (("linux", ("wl-clipboard-rs", "x11rb")), ("macos", ("objc2-app-kit",))):
        target = f'cfg(target_os = "{system}")'
        for key in keys:
            if targets[target]["dependencies"].get(key) != portable["target"][target]["dependencies"][key]:
                raise SystemExit(f"Clipboard dependency {key} differs from the editor.")
    if cli.get("image") != {"workspace": True} or "png" not in manifest(zed)["workspace"]["dependencies"]["image"]["features"]:
        raise SystemExit("The PDF worker needs the workspace PNG encoder.")
    for deps, keys in (
        (cli, ("unicode-general-category", "libloading")),
        (editor, ("resvg", "typst-syntax")),
        (markdown, ("ratex-render", "ratex-layout", "ratex-parser", "ratex-types")),
    ):
        for key in keys:
            if key not in deps or tests.get(key) != deps[key]:
                raise SystemExit(f"Preview dependency {key} differs from the editor. "
                                 "Check tests/portable/Cargo.toml and Cargo.lock.")


if __name__ == "__main__":
    check(Path(sys.argv[1]))
