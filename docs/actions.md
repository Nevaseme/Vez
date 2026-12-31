# Editor actions

[日本語](actions.ja.md) · [Getting started](guide.md) · [Features](features.md) · [Command line](commands.md) · [Settings](settings.md)

These actions take no arguments. They use the active file, selection or a dialog. The `typst::` prefix groups Typst actions. Keep it in the ID, just as you would `vez::`. To process a document from a terminal, use the [Vez CLI](commands.md).

Press **Ctrl+Shift+P** and type the palette name. Use the case-sensitive ID in `keymap.json`. A dash means Vez adds no default key for that action. `ctrl-k v` means **Ctrl+K**, release, then **V**. Shortcuts apply to the file types listed here. Your keymap can override them.

Use local files in a trusted folder. Save a new file at least once. Live operations need a running preview or a Typst source from which to open it. Writing tools that read text require one cursor or selection and at most 8 MiB. For the two Typst menu sections, start from a saved Typst source. Menu titles below refer to the full menu bar. See [mouse and toolbar controls](features.md#preview).

This `keymap.json` example adds a one-time jump.

```json
[
  {
    "context": "Editor && extension == typ",
    "bindings": { "ctrl-alt-j": "typst::RevealInPreview" }
  }
]
```

<a id="preview"></a>
## Preview and navigation

| Command ID | Palette name | Keys | Use | Where / when |
| --- | --- | --- | --- | --- |
| `typst::OpenPreviewToTheSide` | `typst: open preview to the side` | `ctrl-k v`, `f8` | Open Live beside the source. | Typst file. File → Typst → Open preview. |
| `typst::PreviewCurrentFile` | `typst: preview current file` | — | Preview just this file, even if it is a chapter. | Focus the Typst source. |
| `typst::ChoosePreviewDocument` | `typst: choose preview document` | — | Choose and remember a parent for this chapter. | Typst source or … → Preview document. |
| `typst::ReferenceList` | `typst: reference list` | — | List labeled items, find uses or insert a reference. | Writing panel enabled. … → Figures, tables & equations. |
| `typst::CheckDocument` | `typst: check document` | — | Inspect diagnostics, references and page layout. | … → Check document. Refresh after edits. |
| `typst::RevealInPreview` | `typst: reveal in preview` | — | Jump once without changing follow mode. | Live → … → Show cursor once. |
| `typst::SavePreviewPdf` | `typst: save preview pdf` | — | Save the compiled document. Live includes unsaved edits. | Save PDF in Live, PDF or Edit PDF. |
| `typst::TogglePreviewSync` | `typst: toggle preview sync` | — | Pause or resume cursor tracking. | Open Live. Use the crosshair. |
| `typst::RefreshPreview` | `typst: refresh preview` | — | Restart the preview session. | Open preview → … → Refresh. |
| `typst::TogglePreviewWindow` | `typst: toggle preview window` | — | Move the preview to another window or dock it again. | … → Open in separate window or Dock. |
| `typst::PreviewPdf` | `typst: preview pdf` | — | Compile saved files for reading and search. | Save first. Mode menu → PDF. |
| `typst::EditPdf` | `typst: edit pdf` | — | Edit matching source text via the PDF (Preview). | Enable Edit PDF, save the source, then use the mode menu. |
| `typst::PreviewDraft` | `typst: preview draft` | — | Render a draft with placeholders for supported images. | Saved source. Mode menu → Draft. |
| `typst::ToggleLowMemory` | `typst: toggle low memory` | — | Toggle single-page mode and pause or resume Tinymist. | Saved source. Mode menu → Low RAM. |
| `typst::InsertTable` | `typst: insert table` | — | Insert a table from a grid, clipboard, CSV or TSV. | Typst source → … → Insert table. |
| `typst::OptimizeImage` | `typst: optimize image` | — | Insert a reference to an optimized image copy. | Typst source → … → Insert image. |
| `typst::DocumentOutline` | `typst: document outline` | — | Jump to a section, including in a saved chapter. | … → Outline. Save included files first. |

<a id="writing"></a>
## Writing and reading

| Command ID | Palette name | Keys | Use | Where / when |
| --- | --- | --- | --- | --- |
| `vez::Chemistry` | `vez: chemistry` | — | Insert or edit a molecular diagram, formula, molar mass, reaction or grid. | In a local Typst file, choose Research tools → Structures and reactions (SMILES). Select a name or SMILES, or put the cursor in an existing call. |
| `vez::ResearchTools` | `vez: research tools` | — | Access plots, curve fitting, math, diagrams, crystals, XRD, spectra, chemistry and RDKit. | In a saved local Typst file, choose File → Typst → [Research tools](features.md#research). Select text to preload it. |
| `vez::WritingTools` | `vez: writing tools` | — | Search writing and research tools for the current file type. | Local file. File → Typst or preview → … → Writing tools. |
| `vez::NewDocument` | `vez: new document` | — | Create a new document from a built-in template or file. | Choose a destination. Also available under Writing tools. |
| `vez::Cite` | `vez: cite` | — | Search a bibliography and insert citations. | Writing tools → Citations and bibliography or … → Citations. |
| `vez::OpenReferencePdf` | `vez: open reference pdf` | — | Open the PDF associated with a citation. | Place the cursor on a citation. Writing tools → Open cited PDF. |
| `vez::OpenPdf` | `vez: open pdf` | — | Pick a PDF and use the default view. | Also open a PDF with Ctrl+O or the project panel. |
| `vez::OpenPdfAlternate` | `vez: open pdf alternate` | `ctrl-alt-o` | Open a PDF in the opposite view. | File → Open PDF in Separate Window or Open PDF in Tab. |
| `vez::FixSelection` | `vez: fix selection` | — | Suggest fixes for names, delimiters and labels. | Place the cursor at the problem. Writing tools → Fix at cursor. |
| `vez::ConvertLatexMath` | `vez: convert latex math` | — | Convert common LaTeX math to Typst. | Select the formula. Writing tools → Convert LaTeX math selection. |
| `vez::ArrangeFigures` | `vez: arrange figures` | — | Move or resize figures in Live preview and update the source. | Open the main file with F8 → … → [Arrange figures and tables](features.md#arrange). Drag inside a frame or use the bottom right handle. |
| `vez::EditTable` | `vez: edit table` | — | Create or reopen an editable table. | … → Edit table. Put the cursor inside a table made by this tool or pasted from a spreadsheet. |
| `vez::PasteFigure` | `vez: paste figure` | `ctrl-alt-v` | Save a clipboard image and insert a figure. | Copy an image, then use Paste image as figure. |
| `vez::Review` | `vez: review` | — | Attach a comment or propose a replacement. | Select a passage. Writing tools → Review comments and suggestions. |
| `vez::SpellCheck` | `vez: spell check` | — | Check spelling in a supported language. | Writing tools → Check spelling. Uses a Windows dictionary or Hunspell on macOS and Linux. |
| `vez::ExportDocument` | `vez: export document` | — | Export PNG or SVG pages or a ZIP of selected files. | Save first. Writing tools → Export pages or source archive. |
| `vez::Present` | `vez: present` | — | Present a saved document full screen. | Save first. Writing tools → Present saved document. |
| `vez::PreviewSavedDocument` | `vez: preview saved document` | `f8` | Render a saved LaTeX or Quarto file. | Trusted .tex or .qmd file with the corresponding tools installed. |
| `vez::MarkdownNotes` | `vez: markdown notes` | — | Edit a note with formatted headings and links. | Markdown. Choose Apply to return the text to the editor. |
| `vez::LinksAndBacklinks` | `vez: links and backlinks` | — | Find links to and from a note, including missing targets. | Open a Markdown project folder. |
| `vez::Recovery` | `vez: recovery` | — | Save, compare or restore a local draft. | Writing tools → Save or recover draft. Review before saving. |

<a id="typst"></a>
## File → Typst

| Command ID | Palette name | Keys | Use | Where / when |
| --- | --- | --- | --- | --- |
| `vez::CheckManuscript` | `vez: check manuscript` | — | Inspect unsaved chapters and navigate to diagnostics, citations and headings. | Run from the main .typ file in a trusted project. |
| `vez::OpenManuscriptReport` | `vez: open manuscript report` | — | Verify and open a JSON report from the [standalone CLI](../core/README.md). | Run from the main .typ file and select the report. Check again if sources or settings changed. |
| `vez::CompareManuscriptReport` | `vez: compare manuscript report` | — | Recheck the manuscript and compare citation and measurement findings. | Open the main .typ file and select an earlier JSON report. |
| `vez::DocumentSummary` | `vez: document summary` | — | Inspect counts, fonts and the latest compile notification interval. | Typst → Document summary. |
| `vez::FontBrowser` | `vez: font browser` | — | Search fonts and insert a family name. | Typst → Font browser. |
| `vez::AddFontDirectory` | `vez: add font directory` | — | Add a folder to the user font search path. | Typst → Add font folder. Choose a directory. |
| `vez::InsertSymbol` | `vez: insert symbol` | — | Insert a glyph, a symbol reference or its math name. | Typst → Insert symbol. Choose the form for your context. |
| `vez::DocumentLabels` | `vez: document labels` | — | Insert a reference to a workspace label. | Typst → Insert label reference. |
| `vez::ExportWithTinymist` | `vez: export with tinymist` | — | Choose a format or query the document. | Typst → Export with Tinymist. Requires a running server. |
| `vez::ShowPdf` | `vez: show pdf` | — | Export the current document as a PDF for viewing. | Typst → Show PDF. Requires Tinymist. |
| `vez::TemplateGallery` | `vez: template gallery` | — | Create a project with template assets. | Typst → Template gallery. Choose a package and destination. |
| `vez::InsertTemplate` | `vez: insert template` | — | Insert just the template’s main source. | Enable templates. Typst → Insert template. |
| `vez::NewLocalPackage` | `vez: new local package` | — | Create a named local Typst package. | Typst → Packages → Create local package. |
| `vez::OpenLocalPackage` | `vez: open local package` | — | Open an installed local package’s entry file. | Typst → Packages → Open local package. |

<a id="server"></a>
## File → Typst → Tinymist

| Command ID | Palette name | Keys | Use | Where / when |
| --- | --- | --- | --- | --- |
| `vez::PinMain` | `vez: pin main` | — | Keep the current file as the compiler entry point. | Pin main file on the parent source. |
| `vez::UnpinMain` | `vez: unpin main` | — | Release the explicit compiler entry point. | Unpin main file. |
| `vez::ViewSyntaxTree` | `vez: view syntax tree` | — | Inspect syntax for a selection or the entire file. | View syntax tree. Use one selection. |
| `vez::CopyAnsiHighlight` | `vez: copy ansi highlight` | — | Copy highlighted source with ANSI escapes. | Copy ANSI highlight. With no selection, copies the file. |
| `vez::DebugTypst` | `vez: debug typst` | — | Start a Tinymist debugging session. | Save changes, then Debug Typst. |
| `vez::ProfileDocument` | `vez: profile document` | — | Measure compilation time and inspect expensive steps. | Enable timing. Save first, then Profile document. |
| `vez::ProfileServer` | `vez: profile server` | — | Record server requests while you edit. | Profile language server. Click Stop recording in the notification to see the results. |
| `vez::ServerStatistics` | `vez: server statistics` | — | Inspect the project root, font paths and server metrics. | Server statistics. Requires Tinymist. |
| `vez::FileCoverage` | `vez: file coverage` | — | Run Tinymist coverage on the document. | Save the file, then File coverage. |
| `vez::TestCoverage` | `vez: test coverage` | — | Run Typst tests and show coverage. | Save a test document, then Test coverage. |
| `vez::TinymistLog` | `vez: tinymist log` | — | Open Zed’s language server log viewer. | Language server logs. Select Tinymist. |
| `vez::ClearTinymistCache` | `vez: clear tinymist cache` | — | Clear the server’s cached data. | Clear Tinymist cache on a Typst file. |
| `vez::RestartTinymist` | `vez: restart tinymist` | — | Restart the language server for this buffer. | Restart Tinymist on a Typst file. |

<a id="app"></a>
## Vez and Help

| Command ID | Palette name | Keys | Use | Where / when |
| --- | --- | --- | --- | --- |
| `vez::CheckForUpdates` | `vez: check for updates` | — | Check for a Vez release. | Installed editor. Help or ☰ → Check for Updates. |
| `vez::RestartToUpdate` | `vez: restart to update` | — | Download an available release, prompt to restart if it is ready, or check for updates. | Installed editor. Click Update when available. |
| `vez::RestoreOfficialZed` | `vez: restore official zed` | — | Restore the backed-up Zed installation. | Replacement installs only. Settings → Vez → Restore official Zed. |
| `vez::OpenUserGuide` | `vez: open user guide` | — | Open the first-page walkthrough. | Help → Vez manual → Getting started. |
| `vez::OpenFeatureGuide` | `vez: open feature guide` | — | Open feature instructions. | Help → Vez manual → Features. |
| `vez::OpenActionReference` | `vez: open action reference` | — | Open this list. | Help → Vez manual → Editor actions. |
| `vez::OpenCommandReference` | `vez: open command reference` | — | Look up CLI commands. | Help → Vez manual → Command line. |
| `vez::OpenSettingsReference` | `vez: open settings reference` | — | Look up JSON keys and options. | Help → Vez manual → Settings. |

<a id="zed"></a>
## Zed actions used by Vez

| Command ID | Palette name | Keys | Use | Where / when |
| --- | --- | --- | --- | --- |
| `markdown::OpenPreviewToTheSide` | `markdown: open preview to the side` | `ctrl-k v`, `f8` | Open Markdown and math beside the source. | Focus a .md, .markdown, .mdwn, .mdc or .mdx editor. |
| `auto_update::Check` | `auto update: check` | — | Check the bundled Vez release. | Help → Check for Updates in an installed Vez. |

Existing keymaps can still use `zed_typst::CheckForUpdates`, `zed_typst::RestartToUpdate`, `zed_typst::RestoreOfficialZed`.
