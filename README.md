# Zed Typst

[日本語](README.ja.md)

A Windows build of [Zed](https://zed.dev) with a live [Typst](https://typst.app) preview. Click the typeset text to jump back to the source.

**[Download for Windows x64](https://github.com/Nevaseme/zed-typst/releases/latest/download/Zed-Typst-Setup.exe)** · [User guide](docs/guide.md) · [Releases](https://github.com/Nevaseme/zed-typst/releases)

![Typst source on the left and the typeset equation and table on the right](docs/preview.png)

## Getting started

1. Run `Zed-Typst-Setup.exe`. Setup downloads Zed Typst and Tinymist.
2. Choose **Install as a separate editor** to keep your current Zed. To use your existing shortcuts and copy your settings, close Zed and choose **Replace existing Zed**.
3. Open a `.typ` file and press **F8**. The preview updates as you type. [Try the example above](manager/example.typ).

Press **F8** in a Markdown file to preview it with LaTeX math.

Choose **☰ → Check for Updates** or **Help → Check for Updates**. To [restore the original Zed](docs/guide.md#restore-zed), open **Settings → Zed Typst**.

[Build from source](docs/build.md) · [GPL-3.0-or-later](LICENSE)
