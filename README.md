# Vez

[日本語](README.ja.md)

Vez is an independent Windows editor based on [Zed](https://zed.dev) with live [Typst](https://typst.app) preview. Click the typeset text to jump back to the source.

**[Download for Windows x64](https://github.com/Nevaseme/Vez/releases/latest)**

[Getting started](docs/guide.md) · [Features](docs/features.md) · [Editor actions](docs/actions.md) · [Command line](docs/commands.md) · [Settings](docs/settings.md)

![Typst source on the left and the typeset equation and table on the right](docs/preview.png)

## Getting started

1. Run `Vez-Setup.exe`. Setup downloads Vez and Tinymist.
2. Choose **Install as a separate editor** to keep your current Zed. To use your existing shortcuts and copy your settings, close Zed and choose **Replace existing Zed**.
3. Open a `.typ` file and press **F8**. The preview updates as you type. [Try the example above](manager/example.typ).

Press **F8** in a Markdown file to preview it with LaTeX math.

Choose **☰ → Check for Updates** or **Help → Check for Updates**. To [restore the original Zed](docs/features.md#restore), open **Settings → Vez**.

<details>
<summary>Before installing</summary>

**Install as a separate editor** leaves the official Zed executable in place. **Replace existing Zed** saves a recovery copy of the selected `Zed.exe` and replaces it with Vez. Vez checks for changes before restoring the original.

The installer is unsigned. To check your download, get `SHA256SUMS.txt` from the [same release](https://github.com/Nevaseme/Vez/releases/latest). Run `Get-FileHash .\Vez-Setup.exe -Algorithm SHA256` in PowerShell and compare the result with the entry for `Vez-Setup.exe`. Vez checks downloads automatically during updates. See `BUILD.json` for the upstream Zed version and build details.

</details>

<details>
<summary>Upgrading from an older version</summary>

Zed Typst and Vez 0.2.0 or earlier can update in place. If you update manually, choose **Check for Updates** again after restarting with [0.2.1](https://github.com/Nevaseme/zed-typst/releases/latest).

</details>

[Build from source](docs/build.md) · [GPL-3.0-or-later](LICENSE)
