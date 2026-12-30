# Getting started with Vez

[日本語](guide.ja.md) · [Features](features.md) · [Editor actions](actions.md) · [Command line](commands.md) · [Settings](settings.md)

<a id="install"></a>
## Install on Windows

Download [Vez-Setup.exe](https://github.com/Nevaseme/Vez/releases/latest) for Windows x64 and run it with an Internet connection. Setup downloads the editor and Tinymist.

- **Install as a separate editor** keeps Zed available. Choose a folder and optionally add **Open with Vez** to File Explorer.
- **Replace existing Zed** uses your current shortcuts and imports preferences. Close Zed first. You can [restore Zed](features.md#restore) later.

Open **Vez** from Start. Press **Ctrl+K**, then **Ctrl+O**, to open the folder where you keep your work. Trust only projects you know.

For a terminal or AI agent, [set up the command line](commands.md#setup) and run `vez check report.typ --json` to check a saved draft.

<a id="first-page"></a>
## Write a page

Press **Ctrl+N** to create a file and **Ctrl+S** to save it as `report.typ` and paste this example.

```typ
= Results

The sample contains 24 observations.

$ x = (x_1 + x_2) / 2 $
```

1. Press **F8**. The right pane shows the heading, sentence and equation. If it stays empty, check the error above the page.
2. Change **24** to **30**. Live updates before you save. Click the sentence on the right to return to its source.
3. For a second page, add `#pagebreak()` on a new line and type a sentence below it. Scroll the preview back to page one. It stays there while you write on page two. Click the crosshair to resume following your cursor.

<a id="save"></a>
## Save and read a PDF

**Ctrl+S** saves your source. Click **Save PDF** in the preview (under **…** in narrow panes). To export on every save, choose **Ctrl+, → General → Vez → Automatic PDF export → On save**. This includes automatic saves.

**Ctrl+O** opens an existing PDF in a tab. **Ctrl+Alt+O** opens one in a separate window by default. [Read and annotate PDFs](features.md#reader).

<a id="help"></a>
## Find a tool

Open **Help → Vez manual** or **☰ → Vez manual**. Use **File → Typst** for writing tools and **Ctrl+, → General → Vez** for options. **Ctrl+Shift+P** opens the command palette. For example, type `vez: cite` to insert a citation.

For updates, choose **Check for Updates** in **Help** or **☰**. See [installation and recovery](features.md#install) or the [Zed documentation](https://zed.dev/docs/) for general editor controls.
