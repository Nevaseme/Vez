# Vez command line

[日本語](commands.ja.md) · [Getting started](guide.md) · [Features](features.md) · [Editor actions](actions.md) · [Settings](settings.md)

The Windows installer, macOS and Linux desktop trials and [standalone CLI](../core/README.md) share the Rust manuscript checker and compiler interface. The standalone package omits the editor and PDF worker.

Run `vez check report.typ` from your project folder to see errors and warnings without replacing a PDF. Add `--json` to give a script or an AI agent the file and line to fix.

<a id="setup"></a>
## Start in PowerShell

Vez 0.3.13 and later include `bin\vez.exe`. These commands find your installation and make `vez` available in the current terminal, including when you chose a custom folder.

```powershell
$dir = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Nevaseme.ZedTypst').InstallLocation
$env:Path = "$dir\bin;$env:Path"
vez --version
vez --help
```

For future sessions, add the expanded path of `$dir\bin` to your user `Path` in Windows Environment Variables and restart your terminal or AI tool. The default is `%LOCALAPPDATA%\Programs\Vez\bin`. Setup leaves `Path` unchanged. The `Vez.exe` one level above `bin` launches the editor.

<a id="commands"></a>
## Commands

Use `vez COMMAND ARGUMENT [OPTIONS]`. Commands that need a file take one path. `SOURCE` is a saved `.typ` file, `PDF` is a `.pdf` file and `PATH` is an existing file or directory. Relative paths start in the working directory. Quote names with spaces, such as `"Chapter 1.typ"`.

| Command | Argument | Available options | Purpose | Example |
| --- | --- | --- | --- | --- |
| `capabilities` | — | `--json` | Discover commands, options and bundled tools. | `vez capabilities --json` |
| `open` | `PATH` | `--json` | Open a file or directory in Vez. | `vez open .` |
| `preview` | `SOURCE` | `--json` | Open a source and request the same preview as F8. | `vez preview report.typ` |
| `compile` | `SOURCE` | `--output`, `--pdf-standard`, `--root`, `--input`, `--font-path`, `--ignore-system-fonts`, `--tinymist`, `--package-path`, `--package-cache-path`, `--json` | Create or replace a PDF after compilation succeeds. | `vez compile report.typ -o draft.pdf` |
| `check` | `SOURCE` | `--root`, `--input`, `--font-path`, `--ignore-system-fonts`, `--layout`, `--render-issues`, `--pdf-standard`, `--tinymist`, `--package-path`, `--package-cache-path`, `--source-only`, `--profile`, `--checks`, `--strict`, `--compare`, `--json` | Compile and report diagnostics without keeping a PDF. | `vez check report.typ --json` |
| `render` | `PDF` | `--pages`, `--dpi`, `--crop`, `--output`, `--json` | Save selected pages as PNG images using the bundled PDF worker. | `vez render draft.pdf --pages 1,3-5 -o images` |
| `inspect` | `PDF` | `--layout`, `--json` | Read page count and bookmarks from a PDF. | `vez inspect draft.pdf --layout` |
| `fix` | `SOURCE` | `--root`, `--bib`, `--dry-run`, `--apply`, `--only`, `--expect-sha256`, `--json` | Review DOI formatting and optionally update one bibliography. | `vez fix report.typ --dry-run --json` |
| `refs` | `SOURCE` | `--root`, `--bib`, `--unused`, `--duplicates`, `--context`, `--verify`, `--retractions`, `--suggest-fixes`, `--offline-cache`, `--json` | Check which BibTeX and Hayagriva YAML entries appear in citations. | `vez refs report.typ --unused` |
| `evidence` | `SOURCE` | `--root`, `--key`, `--query`, `--pdf`, `--json` | Search a local reference PDF or verify recorded excerpts. Requires the bundled PDF worker. | `vez evidence report.typ --key survey --query "control group" --json` |
| `outline` | `SOURCE` | `--root`, `--json` | List headings with source files, lines and levels. | `vez outline report.typ` |
| `stats` | `SOURCE` | `--root`, `--input`, `--font-path`, `--ignore-system-fonts`, `--tinymist`, `--package-path`, `--package-cache-path`, `--json` | Count pages, characters and words in the typeset document. | `vez stats report.typ --json` |

`open` and `preview` require an active Vez installation. Success means the editor accepted the request. Rendering and compilation can still be in progress. Review any workspace trust prompt before proceeding.

The other commands run without opening the editor. They use saved files and their own command-line options. Unsaved edits and editor settings have no effect. For a paper split into chapters, pass the file that builds the entire paper. `--root` sets the project boundary.

<a id="options"></a>
## Options

Separate each value from its option with a space. For entries marked `…`, repeat the option with each value. Run `vez compile --help` for the options available to a single command.

| Option | Short form | Value | Default | Effect |
| --- | --- | --- | --- | --- |
| `--output` | `-o` | `PATH` | PDF beside the source or current directory | Choose a PDF in an existing directory for `compile`, or a directory or single PNG for `render`. Named outputs replace existing files of the same type. |
| `--pages` | — | `SPEC` | `1` | Select up to 32 distinct pages, starting at 1. Use ranges such as `1,3-5`. |
| `--dpi` | — | `DPI` | `144` | Choose 72 through 300 dpi. Full pages can be at most 3,072 pixels wide and 16,384 pixels high. |
| `--crop` | — | `L,T,R,B` | Entire page | Specify left, top, right and bottom in points from the top left. |
| `--pdf-standard` | — | `STANDARD` | Compiler default | Specify a PDF standard such as `a-2b` or `ua-1`. Must match any `pdfStandard` in the submission profile. |
| `--render-issues` | — | `DIR` | No images | Save up to 16 pages with `check --layout` findings. Red outlines mark known locations. `renderedPages` lists the page numbers and output files. |
| `--root` | — | `DIR` | Source directory | Set the project root. Keep the source and bibliography files inside it. |
| `--input` | — | `KEY=VALUE` … | None added | Pass a string in `sys.inputs`. Each key must be unique. |
| `--font-path` | — | `DIR` … | None added | Add an existing directory to the font search path. |
| `--ignore-system-fonts` | — | — | Search system fonts | Disable automatic system font discovery. |
| `--layout` | — | — | No layout scan | Flag possible text overlaps, clipping, figures or tables near edges and headings near page ends. |
| `--bib` | — | `BIB` … | Detect `#bibliography(…)` | Use only the specified `.bib`, `.yaml` or `.yml` files. |
| `--key` | — | `KEY` | Required | Select one uniquely defined citation key. |
| `--query` | — | `TEXT` | Verify recorded excerpts | Search the text layer of the reference PDF and return locations on up to 32 pages. |
| `--pdf` | — | `FILE` | Recorded PDF or bibliography attachment | Specify a reference PDF relative to the project root. |
| `--unused` | — | — | All entries | Show entries with no recognized citation. |
| `--verify` | — | — | Off | Look up bibliographic identifiers or a title, first author surname and year online. |
| `--retractions` | — | — | Off | Cross-check DOI retractions with OpenAlex. |
| `--suggest-fixes` | — | — | Off | Show proposed field changes for review without writing. |
| `--offline-cache` | — | — | Off | Use the local verification cache only. Make no requests. |
| `--dry-run` | — | — | On | Show a unified diff without writing. |
| `--apply` | — | — | Off | Recheck and atomically replace one bibliography. |
| `--only` | — | `CODES` | All | Select edit codes separated by commas. |
| `--expect-sha256` | — | `HASH` | None | Require the reviewed SHA-256 on apply. |
| `--context` | — | — | Omit | Include each citation location, heading path, sentence and nearby source text. |
| `--duplicates` | — | — | All entries | Group duplicate keys and entries matching by identifier or title, year and first author. |
| `--profile` | — | `NAME_OR_PATH` | None | Use a submission profile name or project-relative JSON path. |
| `--checks` | — | `NAMES` | `default` | Select checks by comma-separated names. |
| `--strict` | — | — | Allow warnings | Return exit code 1 for warnings. |
| `--source-only` | — | — | Compile | Check sources and dependencies. Cannot be combined with `--layout`. |
| `--compare` | — | `JSON` | No comparison | Compare with a previous report for the same main file. |
| `--tinymist` | — | `FILE` | Bundled | Select an executable you trust. |
| `--package-path` | — | `DIR` | Typst data | Search installed packages here. Relative to the project root. |
| `--package-cache-path` | — | `DIR` | Typst cache | Search previously downloaded packages here. Relative to the project root. |
| `--json` | — | — | Plain text | Write one UTF-8 JSON object to stdout on success or failure. |
| `--help` | `-h` | — | Run normally | Show `vez --help` or `vez COMMAND --help`. Use without other arguments. |
| `--version` | `-V` | — | Run normally | Print the currently selected version with `vez --version`. |
| `--` | — | — | Parse options | Treat the last argument as a path, as in `vez check -- -draft.typ`. |

```powershell
vez compile chapters/report.typ --root . --input mode=draft --input lang=ja --font-path fonts -o draft.pdf
vez refs chapters/report.typ --root . --bib refs.bib --bib books.bib --unused
```

<a id="automation"></a>
## Check a draft with an agent or script

Run `vez capabilities --json` first. If `companions.pdf` is `true`, include `--layout` to inspect the typeset pages. Choose trusted tools yourself. Use the same inputs, fonts and packages for both checks.

```powershell
vez check report.typ --layout --json > before.json
$report = Get-Content before.json -Raw | ConvertFrom-Json
$report.diagnostics | Format-Table code, severity, path, line, column, page, message
# After editing and saving the manuscript
vez check report.typ --layout --compare before.json --json > after.json
```

`check` emits a `manuscript/4` report. `main` and `diagnostics[].path` are relative to the project. Lines, Unicode scalar columns and pages start at one. Layout warnings have `origin` set to `vez-pdf`. The four `bounds` values give left, top, right and bottom in points from the top left. `pages` gives the page count and `coverage.layout` is `checked`, `not_run` or `unverifiable`. In Zed, `vez: open manuscript report` repeats the check locally and requires a match.

Exit `0` means completed, `1` indicates findings, `2` a usage or execution failure, and `3` incomplete coverage. Inspect `coverage` and `findings` even when `ok` is true. Authors decide whether sources support a claim. Both `@local` and `@preview` use installed versions. Missing packages produce `VEZ_PACKAGE_UNAVAILABLE`.

`open`, `preview`, `inspect`, `refs`, `outline` and `stats` return the requested operation, PDF information, bibliography, headings or typeset counts in `result`. `compile` replaces a PDF only after a successful check and a final verification of input files.

<a id="verification"></a>
### Verify or edit bibliography files

`refs --verify` and `fix` select a single `.bib`, `.yaml` or `.yml` file next to the source. If multiple files qualify, select one with `--bib`. Neither command reads the manuscript or attached PDFs. Source filters such as `--context`, `--unused` and `--duplicates` belong to ordinary `refs`.

`vez refs report.typ --bib refs.bib --verify --retractions --suggest-fixes --json` contacts the relevant services among Crossref, OpenAlex, PubMed and arXiv. Requests use a DOI, PMID or arXiv ID. Only entries without an identifier can send the normalized title, first author's surname and year. The timeout is 10 seconds per entry and 60 seconds overall. Online requests need curl in the Windows system directory or `/usr/bin/curl` on macOS and Linux.

Read `entries[].status` for `verified`, `mismatch`, `preprint_published`, `retracted`, `not_found` or `network_error`. A missing record alone cannot establish fabrication. Check `reason` if `complete` is false. Add `--offline-cache` to read only `.vez/cache/refs-verify.json`. The cache separates requests with and without `--retractions`. Read `checkedAtUnix` for the original lookup date. Missing records give `cache_miss`. Caches and diffs can contain bibliography details.

`vez fix report.typ --bib refs.bib --json` returns `result.diff` and the original `result.sha256`. `VEZ_DOI_URL` strips resolver URLs from DOI fields and `VEZ_DOI_LINK` upgrades old URL fields to `https://doi.org/` links. Both preserve identifier case and require a literal value. Manuscript quantities and online suggestions stay unchanged. After reviewing the diff, add `--apply --expect-sha256 HASH` to the same command with the reviewed hash. See the [agent workflow](skills/vez-manuscript/SKILL.md).

<a id="submission"></a>
### References and submission rules

`refs --context` includes manuscript excerpts and bibliography paths. Check what you can share before sending results to an AI tool. Entries with uncertain use have `used` set to `null` and are excluded from `--unused`. Review duplicate candidates before making changes.

The default checks are `draft`, `captions`, `hardcoded-refs`, `units` and `unused-labels`. Add `--checks default,duplicate-labels` to include repeated labels with no references. The `diagnosticDiff` in `--compare` ignores changes in line numbers. Different inspection conditions or coverage set `comparable` to `false`.

`check --layout` matches bookmarks and text near internal links in a single typeset PDF. The `page` fields in `headings`, `references` and `labels` start at 1. Duplicate headings, unreferenced labels and ambiguous references can have a `null` page and `unverifiable` mapping coverage. `VEZ_FLOAT_DRIFT` flags figures or tables placed before their first reference or at least three pages later.

`vez check report.typ --layout --render-issues review --json` writes pages with findings to files such as `review/page-0001.png`. Reopening the report ignores image paths. For a closer look, run `vez render draft.pdf --pages 2 --crop 40,60,320,220 -o detail.png`. Images are limited to 16,777,216 pixels each and 134,217,728 pixels per request. An explicit destination allows replacement of existing PNGs.

`VEZ_LOW_DPI_IMAGE` flags effective resolution below 150 dpi at printed size. Override the threshold with `minImageDpi`. `VEZ_FONT_FALLBACK` flags unknown families or the absence of an unambiguous static first choice in the PDF. This check does not verify individual glyphs. Tinymist applies `pdfStandard` during compilation.

Save submission rules in `.vez/profiles/journal.json`. Specify `schema` and at least one rule.

```json
{
  "schema": 1,
  "minPages": 2,
  "maxPages": 8,
  "paper": "a4",
  "minImageDpi": 300,
  "pdfStandard": "a-2b",
  "maxCharacters": 12000,
  "abstractHeading": "Abstract",
  "maxAbstractCharacters": 600,
  "requiredHeadings": ["Methods", "Results"],
  "forbidUnusedReferences": true,
  "forbiddenTerms": ["Example University"]
}
```

```powershell
vez refs report.typ --duplicates --json
vez refs report.typ --context --json
vez check report.typ --profile journal --strict --json
```

Use a regular project file up to 64 KiB. The report includes its relative path and SHA-256 in `conditions.profile`. Paper sizes are `a4`, `a5`, `b5` (ISO) and `letter` in either orientation. Page checks require compilation and a PDF worker. If these are unavailable, `coverage.profile` is `unverifiable`.

`profileCounts` counts non-whitespace Unicode scalars in static body text. It excludes headings, equations, code and dynamically generated strings. By default the abstract starts at an Abstract, 要旨 or 概要 heading and ends at the next heading of equal or higher rank. Forbidden terms also match literal strings and raw code samples. Review the final PDF for anonymity and compliance.

<a id="limits"></a>
## Interpreting results

- `refs` and `outline` follow literal `include` and `import` paths. They read each file once. Dynamically built paths, headings and citations may be missed. `refs` recognizes `@key`, `#cite(<key>)` and literal keys such as `#cite(label("a/b"))`. Check the source before deleting any entry marked unused.
- The source scan accepts less than 32 MiB across up to 1,500 files and reports up to 20,000 headings. Bibliographies are limited to 32 MiB in total.
- `stats` reads the first 100,000 PDF text characters per page, including page numbers and references. For languages without spaces between words, use `characters` to estimate length.
- `--layout` looks at the first 60,000 text characters and up to 50,000 drawing objects per page. Equations or decoration can trigger a warning. Compilation times out after 120 seconds and editor requests after 60 seconds.
