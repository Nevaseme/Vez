# Settings

[日本語](settings.ja.md) · [Getting started](guide.md) · [Features](features.md) · [Editor actions](actions.md) · [Command line](commands.md)

Press **Ctrl+,**, choose **General → Vez**, then hover over an option to see its JSON key. To try a change, turn on **Pages** under **Status bar**, open a Typst preview and look at the bottom of the window. Switch it off to return to the default.

**Edit settings.json** opens the selected settings file. A dotted path in the tables represents nested objects. For example, this user setting keeps Live still while typing and shows the page count.

```json
{
  "vez": {
    "preview": { "click_only": true },
    "status": { "pages": true }
  }
}
```

Merge the example into your existing settings. A change in the window updates the file. Saving JSON updates the controls. Remove a key to inherit its parent value. The controls omit redundant overrides, including when you undo a change. An explicit value may remain when it overrides a different inherited value.

- **User**. All `vez.*` options below apply across workspaces. Keep these in your user settings. Enable the status bar or writing panel before customizing its contents.
- **Project**. Select the project in Settings for output and font folders. For other overrides, edit `.zed/settings.json`. The `lsp.tinymist.settings` and `languages.Typst` keys can vary by project. The displayed default is the Vez preset before inherited overrides. `unset` means no value is supplied. Numeric widths are presets, not an exhaustive range.
- **Invalid values**. Fix the key named in the warning or remove it. For example, `"follow": "true"` needs a boolean, `"follow": true`. Other valid Vez options still apply. Tinymist may accept values outside the presets.
- **Shortcuts**. Use [keymap.json](actions.md) for keys. See [Zed settings](https://zed.dev/docs/reference/all-settings) for standard editor options.

<a id="preview"></a>
## Language and preview

| JSON path | Type | Default | Choices | Effect |
| --- | --- | --- | --- | --- |
| `vez.japanese_ui` | boolean | `false` | `true`, `false` | Show supported menus and controls in Japanese. English is the default. |
| `vez.preview.follow` | boolean | `true` | `true`, `false` | Follow the source cursor when a Live preview opens. Enabled by default. |
| `vez.preview.always_follow` | boolean | `false` | `true`, `false` | Keep the current line centered in Live. After scrolling, move the cursor, type or click in the source to center it again. |
| `vez.preview.pause_on_scroll` | boolean | `true` | `true`, `false` | Pause following when you scroll Live. Use the crosshair to return to the cursor. Enabled by default. |
| `vez.preview.click_only` | boolean | `false` | `true`, `false` | Follow clicks in the source but keep the page still while typing or moving with arrow keys. |
| `vez.preview.source_double_click` | string | `select_word` | `select_word`, `reveal_once`, `resume_follow` | Select a word, center the clicked location in Live without changing Follow, or center it and turn on Follow. In either jump mode, drag to select. |
| `vez.preview.cursor_ring` | boolean | `true` | `true`, `false` | Briefly mark the matching position in Live when the source cursor moves. |
| `vez.preview.save_only` | boolean | `false` | `true`, `false` | Refresh Live only after saving. This does not enable PDF export. |
| `vez.preview.partial` | boolean | `true` | `true`, `false` | Render visible pages first to reduce work in long documents. |
| `vez.preview.dark` | boolean | `false` | `true`, `false` | Use dark paper in Live and PDF views without changing exported files. |
| `vez.preview.draft` | boolean | `true` | `true`, `false` | Offer Draft mode, which replaces heavy figures with placeholders. |
| `vez.preview.low_ram` | boolean | `true` | `true`, `false` | Offer Low RAM mode, which pauses background work and automatic PDF export. |
| `vez.preview.auto_root` | boolean | `true` | `true`, `false` | Find the main document when opening a preview from an included chapter. |

<a id="pdf"></a>
## Reading and exporting PDFs

| JSON path | Type | Default | Choices | Effect |
| --- | --- | --- | --- | --- |
| `vez.pdf.separate_window` | boolean | `false` | `true`, `false` | Open PDFs in a separate window by default. Ctrl+Alt+O uses the opposite choice. |
| `vez.pdf.edit` | boolean | `false` | `true`, `false` | Enable experimental editing of the Typst source from PDF mode. |
| `vez.pdf.after_pdf` | string | `ask` | `ask`, `save`, `vez`, `system` | After exporting a single PDF, ask (default), save only, or open with Vez or the system app. |
| `vez.pdf.after_png` | string | `save` | `save`, `vez`, `system` | After PNG export, save only (default) or open with Vez or the system app. |
| `vez.pdf.after_svg` | string | `save` | `save`, `vez`, `system` | After SVG export, save only (default) or open with Vez or the system app. |
| `vez.pdf.context_export` | boolean | `true` | `true`, `false` | Show export commands for saved Typst files in the project panel. |

<a id="writing"></a>
## Writing and images

Use a relative path such as `figures/plots`. Use forward slashes and omit `..`.

| JSON path | Type | Default | Choices | Effect |
| --- | --- | --- | --- | --- |
| `vez.writing.doi_paste` | string | `text` | `text`, `cite`, `references` | Keep a pasted DOI as text, cite it, or list it only in the bibliography. Conversion sends new DOIs to doi.org. Confirm before adding to the `.bib` file. Undo in the editor keeps the entry. |
| `vez.writing.bibliography_style` | string | `ieee` | `ieee`, `apa`, `chicago`, `mla` | Style for new bibliographies. Existing style rules in the document take precedence. |
| `vez.writing.image_folder` | string | `""` | — | Folder for pasted images, relative to the source or project root. An empty string uses the base folder itself. |
| `vez.writing.template` | boolean | `true` | `true`, `false` | Offer templates when inserting a new Typst document. |
| `vez.writing.paste_project` | boolean | `false` | `true`, `false` | Resolve the pasted image folder from the project root instead of the source folder. |
| `vez.writing.paste_tables` | boolean | `true` | `true`, `false` | Convert spreadsheet ranges pasted on an empty line to editable Typst tables. |
| `vez.writing.drag_contents` | boolean | `false` | `true`, `false` | Show figure contents inside the moving frame in Live preview. |
| `vez.writing.paste` | boolean | `true` | `true`, `false` | Save pasted images and insert the corresponding Typst code. |
| `vez.writing.drop_files` | boolean | `true` | `true`, `false` | Insert Typst code when dropping a supported file onto the source. |
| `vez.writing.comments` | boolean | `true` | `true`, `false` | Continue // comments on the next line when you press Enter. |
| `vez.writing.chemistry` | boolean | `true` | `true`, `false` | Offer SMILES snippets and add imports for top-level chemistry calls in trusted local Typst files. Turning this off keeps the chemistry dialog and existing documents available. |
| `vez.writing.plots` | boolean | `false` | `true`, `false` | Plot numeric columns from CSV, Excel and MATLAB files. Install and remove files under [Research tools](features.md#research). |
| `vez.writing.regression` | boolean | `false` | `true`, `false` | Fit polynomials, exponential or Gaussian curves to numeric data. Install and remove files under [Research tools](features.md#research). |
| `vez.writing.algebra` | boolean | `false` | `true`, `false` | Differentiate, integrate, solve or transform an expression locally. Install and remove files under [Research tools](features.md#research). |
| `vez.writing.diagrams` | boolean | `false` | `true`, `false` | Draw Mermaid and DOT diagrams locally. Install and remove files under [Research tools](features.md#research). |
| `vez.writing.crystals` | boolean | `false` | `true`, `false` | Draw a unit cell and calculate powder diffraction peaks from a CIF. Install and remove files under [Research tools](features.md#research). |
| `vez.writing.spectra` | boolean | `false` | `true`, `false` | Plot IR, Raman and NMR spectra from JCAMP-DX or XY data. Install and remove files under [Research tools](features.md#research). |
| `vez.writing.rdkit` | boolean | `false` | `true`, `false` | Allow local RDKit drawings and calculations under Research tools. [Writing tools](features.md#chemistry) manages the download. Turning this off keeps installed files. |
| `vez.writing.lists` | boolean | `true` | `true`, `false` | Continue a Typst list when you press Enter. |
| `vez.writing.profile` | boolean | `true` | `true`, `false` | Offer timing analysis for slow compilations. |

<a id="status"></a>
## Status bar

| JSON path | Type | Default | Choices | Effect |
| --- | --- | --- | --- | --- |
| `vez.status.enabled` | boolean | `true` | `true`, `false` | Show Typst information in the status bar. |
| `vez.status.compile_state` | boolean | `true` | `true`, `false` | Show whether the document is compiling or has errors. |
| `vez.status.characters` | boolean | `false` | `true`, `false` | Show the character count in the status bar. |
| `vez.status.words` | boolean | `false` | `true`, `false` | Show the word count in the status bar. |
| `vez.status.pages` | boolean | `false` | `true`, `false` | Show the compiled page count in the status bar. |
| `vez.status.source_name` | boolean | `false` | `true`, `false` | Show which source file is being compiled in the status bar. |

<a id="panel"></a>
## Writing panel

| JSON path | Type | Default | Choices | Effect |
| --- | --- | --- | --- | --- |
| `vez.panel.enabled` | boolean | `true` | `true`, `false` | Show the writing panel in the Typst preview. |
| `vez.panel.headings` | boolean | `true` | `true`, `false` | Navigate to sections from the writing panel. |
| `vez.panel.labels` | boolean | `true` | `true`, `false` | List labeled figures, tables and equations in the writing panel. |
| `vez.panel.citations` | boolean | `true` | `true`, `false` | Find and insert bibliography references in the writing panel. |
| `vez.panel.symbols` | boolean | `true` | `true`, `false` | Find and insert symbols in the writing panel. |

<a id="checks"></a>
## Document checks

| JSON path | Type | Default | Choices | Effect |
| --- | --- | --- | --- | --- |
| `vez.checks.missing_fonts` | boolean | `true` | `true`, `false` | Report unavailable fonts in the document summary. |
| `vez.checks.unused` | boolean | `true` | `true`, `false` | Check for labels that the document never references. |
| `vez.checks.uncited` | boolean | `true` | `true`, `false` | Check for bibliography entries without citations. |
| `vez.checks.broken` | boolean | `true` | `true`, `false` | Check for references with missing targets. |
| `vez.checks.todos` | boolean | `true` | `true`, `false` | Find TODOs and unfinished passages when checking a document. |
| `vez.checks.units` | boolean | `true` | `true`, `false` | Check for inconsistent spacing between numbers and units. |
| `vez.checks.layout` | boolean | `true` | `true`, `false` | Include PDF layout issues in the document check. |

<a id="format"></a>
## Formatting and lint

| JSON path | Type | Default | Choices | Effect |
| --- | --- | --- | --- | --- |
| `lsp.tinymist.settings.formatterMode` | string | `typstyle` | `typstyle`, `typstfmt`, `disable` | Choose the formatter for Typst source files. |
| `languages.Typst.format_on_save` | string | `on` | `on`, `off` | Format the source whenever you save. PDF export is independent. |
| `lsp.tinymist.settings.formatterPrintWidth` | integer | `120` | `80`, `100`, `120`, `160` | Set the target line length for the formatter. |
| `lsp.tinymist.settings.formatterIndentSize` | integer | `2` | `2`, `4`, `8` | Set the number of spaces per indentation level. |
| `lsp.tinymist.settings.formatterProseWrap` | string | `none` | `none`, `fill`, `sentence` | Keep manual line breaks, wrap to the target width, or start each sentence on a new line. |
| `lsp.tinymist.settings.lint.enabled` | boolean | `false` | `true`, `false` | Report potential problems even when the document compiles. |
| `lsp.tinymist.settings.lint.when` | string | `onSave` | `onSave`, `onType` | Run lint checks on save or while typing. |

<a id="completion"></a>
## Completions and highlighting

| JSON path | Type | Default | Choices | Effect |
| --- | --- | --- | --- | --- |
| `lsp.tinymist.settings.completion.symbol` | string | `step` | `step`, `stepless` | Choose whether to complete a symbol in stages or in one step. |
| `lsp.tinymist.settings.completion.postfix` | boolean | `true` | `true`, `false` | Offer completions after an expression followed by a dot. |
| `lsp.tinymist.settings.completion.postfixUfcs` | boolean | `true` | `true`, `false` | Offer functions that can take the preceding expression as an argument. |
| `lsp.tinymist.settings.completion.postfixUfcsLeft` | boolean | `true` | `true`, `false` | Offer calls with room for an argument before the expression. |
| `lsp.tinymist.settings.completion.postfixUfcsRight` | boolean | `true` | `true`, `false` | Offer calls with room for an argument after the expression. |
| `lsp.tinymist.settings.inlayHints.packageVersionStatus` | boolean | `true` | `true`, `false` | Show version hints next to imported packages. |
| `lsp.tinymist.settings.semanticTokens` | string | `enable` | `enable`, `disable` | Color identifiers according to their role in the document. |

<a id="project"></a>
## Compilation, paths and fonts

| JSON path | Type | Default | Choices | Effect |
| --- | --- | --- | --- | --- |
| `lsp.tinymist.settings.systemFonts` | boolean | `true` | `true`, `false` | Allow Tinymist to use fonts installed on this computer. |
| `lsp.tinymist.settings.compileStatus` | string | `enable` | `enable`, `disable` | Let Tinymist report compilation progress to the editor. |
| `lsp.tinymist.settings.exportTarget` | string | `paged` | `paged`, `html`, `bundle` | Choose paged output, HTML or a bundle for Tinymist exports. |
| `lsp.tinymist.settings.projectResolution` | string | `singleFile` | `singleFile`, `lockDatabase` | Choose how Tinymist identifies the project for each source file. |
| `lsp.tinymist.settings.syntaxOnly` | string | `auto` | `auto`, `enable`, `disable`, `onPowerSaving` | Limit analysis to syntax. Some completions and diagnostics may be unavailable. |
| `lsp.tinymist.settings.exportPdf` | string | `never` | `never`, `onDocumentHasTitle`, `onSave`, `onType` | Export manually, only for titled documents, on save (including auto-save), or on each edit. Low RAM suspends automatic export. |
| `lsp.tinymist.settings.outputPath` | string | `$root/$dir/$name` | `$root/$dir/$name`, `$root/target/$dir/$name` | Write automatic exports beside the source or under target. Project settings also accept a custom folder. |
| `lsp.tinymist.settings.typstExtraArgs` | string[] | `unset` | — | Extra Tinymist arguments. Manuscript checks read only `--package-path` and `--package-cache-path`. Use absolute paths to match Live preview. |
| `lsp.tinymist.settings.fontPaths` | string[] | `unset` | — | Additional font folders. Use Add font folder for all projects, or select a project to add and pause folders there. |
| `lsp.tinymist.settings.vezDisabledFonts` | string[] | `unset` | — | Project only. Vez keeps paused font paths here so you can re-enable them. Use the project controls. |
| `lsp.tinymist.settings.inputs` | object | `unset` | — | JSON string pairs available through `sys.inputs`. Use a project override for a particular paper. |
| `lsp.tinymist.settings.rootPath` | string | `unset` | — | Set the Tinymist project root in JSON if automatic resolution is unsuitable. This is separate from choosing the main file. |

<a id="examples"></a>
## Export on save for one project

Put this in `.zed/settings.json`. Save `report.typ` with **Ctrl+S** and look for `target/report.pdf` if the source is at the project root.

```json
{
  "lsp": {
    "tinymist": {
      "settings": {
        "exportPdf": "onSave",
        "outputPath": "$root/target/$dir/$name"
      }
    }
  }
}
```

<a id="local"></a>
## Settings kept on this PC

Installation choices, automatic updates, Setup language and the previous version belong to the installation. Use [Settings → Vez](features.md#install) or Setup. The current follow state, reading position, notes, draft snapshots and remembered chapter choices are managed separately from user preferences.
