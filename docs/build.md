# Building Vez

[README](../README.md) · [日本語](build.ja.md)

Use Windows x64, PowerShell 7, Git, Python 3.11+, Rustup, Visual Studio C++ tools with Spectre-mitigated libraries, the Windows SDK and .NET Framework 4.8.

Windows Setup and the updater require .NET Framework. Writing and reading tools run in the editor and its bundled PDF worker.

The Rust launcher at `bin/vez.exe` checks the installation and selected slot on each invocation. It starts CLI versions from 0.3.13 onward directly. The manager still handles older slots after rollback. Existing launchers are migrated only when the recorded path and hash in `console.json` match.

Run `cargo test --locked --manifest-path manager/Cargo.toml` to check slot selection. On Windows, `./tests/Tools.ps1` also checks rollback, isolated profiles, arguments and error responses in disposable installations.

## Local checks

From the repository root, run the checks for the part you changed.

```powershell
./tests/Preview.ps1
./builder/Build-Manager.ps1 -Test
./tests/Tools.ps1
python tests/test_core.py
python tests/test_buttons.py
python tests/test_manual.py
```

Add new command and setting rows in both languages. Run `python tests/manual.py --write` to refresh CLI arguments and options, palette names, keys, types, defaults and choices. The last columns describe when and how to use each item.

Run `cargo test --locked --workspace --all-features --manifest-path adapters/Cargo.toml` to test the writing library, PDF protocol and worker independently of Zed. The [host integration guide (Japanese)](../adapters/README.md) covers document revisions, edit ranges and PDFium placement.

## Build a release

Download `BUILD.json` from the [release](https://github.com/Nevaseme/Vez/releases) and place it in the repository root. Use the release tag for packaging. If the editor was reused, run the editor build at `builderCommit` and copy `out/core` into the release checkout.

```powershell
$b = Get-Content ./BUILD.json -Raw | ConvertFrom-Json
./builder/Build-Editor.ps1 -Version $b.version -Commit $b.commit
./builder/Package.ps1 -Tag $b.tag -Builder $b.builderCommit
python builder/core.py check-package
./tests/Tools.ps1
./tests/Install.ps1 -PreviewClicks
```

- `python tests/test_buttons.py` checks Vez's GPUI buttons and checkboxes, event handlers, update operations and tool forms. Update the inventory and interaction tests when adding a control.
- `./tests/Tools.ps1` checks the Setup controls, CLI and PDF worker in a disposable installation.
- `./tests/Install.ps1 -PreviewClicks` exercises preview, PDF, settings and update controls in the packaged editor. A test helper records update requests. The test fails if cancelling a confirmation starts an installation change.

To repeat one group, run `pwsh -NoProfile -File ./tests/PreviewClicks.ps1 -Slot <version-directory> -Only Reader` in a separate process. Point `-Slot` at the directory containing `app` and `runtime`. Choose `Tools`, `Reader`, `Preview`, `Settings`, `Updates`, `Reports` or `Session` for `-Only`. Some controls, including external links, are checked only in source.

`-Only Cover` checks that moving from page three back to the cover places the cursor ring on the correct title, date and named fields and leaves the source unchanged.

The first run builds the [Rust test driver](../tests/desktop/Cargo.toml). It launches the editor with a disposable profile on a private Windows desktop, reads controls using Windows UI Automation and closes the test job to stop child processes on exit. On a runner without an interactive window station, only the editor click test is skipped, with a warning in the log.

The package is in `out/release`. To build Setup and the update helper, run `./builder/Build-Manager.ps1`. Keep the helper's filename `Zed-Typst-Manager.exe` for compatibility with existing installations.

## Distribution

Set the Vez product version in [manager/Cargo.toml](../manager/Cargo.toml) and update that crate’s lockfile. Packaging compares the PE version resources in Setup and the manager. The updater version prefixes the product version with a generation number. The release tag tracks the upstream Zed version and the workflow run ID. Keep the repository URL and legacy asset names stable because old clients verify them before updating.

[Build editor](../.github/workflows/build.yml) checks the stable Zed release on push, on a schedule and on manual runs. [Build inputs](../builder/core.py) determine whether to rebuild the editor, reuse it for packaging or skip publication. A manual run with `force` bypasses the compiler cache.

[Portability checks](../.github/workflows/portable.yml) run shared tests on Windows, Linux and macOS. Linux and macOS runners also compile the editor, CLI and PDF worker. They unpack a test package, check startup metadata and action names, run the six headless CLI commands and render a PDF. They also check companion discovery, first launch and preservation of existing preferences with read-only installation directories. The `vez-desktop-candidate-*` artifacts contain Linux x86_64 tarballs or macOS arm64 and x86_64 app bundles in tarballs and disk images, with corresponding sources and SHA-256 checksums. Manual GUI tests, Developer ID signing, notarization and publication are separate steps.

[Suite selection](../builder/portable_ci.py) uses the complete push range when available. Dispatch manually to run all suites and select `cold` to bypass cache restore and save. Parser Git objects and Cargo dependencies are reused across runs on each OS. The desktop jobs on macOS and Linux save one local sccache snapshot per architecture, OS, Rust toolchain and dependency lock, capped at 896 MiB each. On a hit the local limit is 5 GiB and the snapshot is left unchanged. Compare the same Zed and Vez revisions, including cache transfer time as well as Cargo time and hits in the job summary.

The build applies [Git patches](../patches) to a fresh Zed checkout. If a patch no longer matches, Git tries a three-way merge with the original files. Conflicts stop the build. A clean merge can still require changes to match upstream Rust APIs.

To test the writing tools on macOS or Linux:

- Put PDFium next to `vez-pdf`. Keep Tinymist beside the executables in `Vez/bin` on Linux and `Vez.app/Contents/MacOS` on macOS. The isolated trial uses `../runtime/tinymist` relative to `app`.
- Tables, citation search, local chemical names, SMILES, proofreading, LaTeX math conversion, reviews, notes and ZIP creation work without Python. Spelling uses Hunspell and a dictionary on macOS and Linux, and system dictionaries on Windows. Optional research tools require standard CPython 3.12–3.14.
- Install research libraries from Writing tools when needed. To check installation, calculation and removal, run `python3 -I -B tests/portable_research.py`. It downloads libraries into a temporary directory.

[tinymist.json](../builder/tinymist.json) records the Tinymist version and SHA-256 digests for each platform. When updating it, also update the [dependency notice](../licenses/DEPENDENCIES-NOTICE.txt).

[Publish Windows release](../.github/workflows/publish.yml) verifies the package, tests installation, updates and recovery, then publishes an immutable release. Use `build_id` to package an existing successful build while its artifacts are available.

The editor changes, Setup and the update helper use [GPL-3.0-or-later](../LICENSE). Each release includes `editor-sources.zip` and `dependency-sources.zip`. The corresponding tag contains [Setup and the update helper](../manager), and the [build scripts](../builder). Third-party notices are in the Windows package under `licenses/`.

Run `cargo test --locked --manifest-path core/Cargo.toml -- --include-ignored` with `VEZ_TEST_TINYMIST` pointing to the compiler to verify the standalone CLI and editor report reader. Use `-Only Manuscript` in PreviewClicks.ps1 to check unsaved edits and chapter navigation. Run it with `-Only Evidence -Cli <standalone vez.exe>` to open a real CLI report, review the linked PDF and CSV, edit both claims and compare the results.
