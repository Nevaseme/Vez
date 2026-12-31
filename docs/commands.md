# Vez command line

[日本語](commands.ja.md) · [Getting started](guide.md) · [Features](features.md) · [Editor actions](actions.md) · [Settings](settings.md)

For checks linked to source PDFs and measurements, see the [standalone CLI](../core/README.md). This page covers the Windows bundled CLI.

Run `vez check report.typ` from your project folder to see errors and warnings without replacing a PDF. Add `--json` to give a script or an AI agent the file and line to fix.

<a id="setup"></a>
## Start in PowerShell

Vez 0.2.6 and later include `bin\vez.exe`. These commands find your installation and make `vez` available in the current terminal, including when you chose a custom folder.

```powershell
$dir = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Nevaseme.ZedTypst').InstallLocation
$env:Path = "$dir\bin;$env:Path"
vez --version
vez --help
```

For future sessions, add the expanded path of `$dir\bin` to your user `Path` in Windows Environment Variables and restart your terminal or AI tool. The default is `%LOCALAPPDATA%\Programs\Vez\bin`. Setup leaves `Path` unchanged. The `Vez.exe` one level above `bin` launches the editor.

<a id="commands"></a>
## Commands

Use `vez COMMAND ARGUMENT [OPTIONS]`. Each command takes one path. `SOURCE` is a saved `.typ` file, `PDF` is a `.pdf` file and `PATH` is an existing file or directory. Relative paths start in the working directory. Quote names with spaces, such as `"Chapter 1.typ"`.

| Command | Argument | Available options | Purpose | Example |
| --- | --- | --- | --- | --- |
| `open` | `PATH` | `--json` | Open a file or directory in Vez. | `vez open .` |
| `preview` | `SOURCE` | `--json` | Open a source and request the same preview as F8. | `vez preview report.typ` |
| `compile` | `SOURCE` | `--output`, `--root`, `--input`, `--font-path`, `--ignore-system-fonts`, `--json` | Create or replace a PDF after compilation succeeds. | `vez compile report.typ -o draft.pdf` |
| `check` | `SOURCE` | `--root`, `--input`, `--font-path`, `--ignore-system-fonts`, `--layout`, `--json` | Compile and report diagnostics without keeping a PDF. | `vez check report.typ --json` |
| `inspect` | `PDF` | `--layout`, `--json` | Read page count and bookmarks from a PDF. | `vez inspect draft.pdf --layout` |
| `refs` | `SOURCE` | `--root`, `--bib`, `--unused`, `--json` | Check which BibTeX entries appear in citations. | `vez refs report.typ --unused` |
| `outline` | `SOURCE` | `--root`, `--json` | List headings with source files, lines and levels. | `vez outline report.typ` |
| `stats` | `SOURCE` | `--root`, `--input`, `--font-path`, `--ignore-system-fonts`, `--json` | Count pages, characters and words in the typeset document. | `vez stats report.typ --json` |

`open` and `preview` require an active Vez installation. Success means the editor accepted the request. Rendering and compilation can still be in progress. Review any workspace trust prompt before proceeding.

The other six commands run without opening the editor. They use saved files and their own command-line options. Unsaved edits and editor settings have no effect. For a paper split into chapters, pass the file that builds the entire paper. `--root` sets the project boundary.

<a id="options"></a>
## Options

Separate each value from its option with a space. For entries marked `…`, repeat the option with each value. Run `vez compile --help` for the options available to a single command.

| Option | Short form | Value | Default | Effect |
| --- | --- | --- | --- | --- |
| `--output` | `-o` | `PDF` | PDF beside the source, with the same base name | Write a `.pdf` in an existing directory. Success replaces the destination without a prompt. |
| `--root` | — | `DIR` | Source directory | Set the project root. Keep the source and bibliography files inside it. |
| `--input` | — | `KEY=VALUE` … | None added | Pass a string in `sys.inputs`. Each key must be unique. |
| `--font-path` | — | `DIR` … | None added | Add an existing directory to the font search path. |
| `--ignore-system-fonts` | — | — | Search system fonts | Disable automatic system font discovery. |
| `--layout` | — | — | No layout scan | Flag possible text overlaps, clipping, figures or tables near edges and headings near page ends. |
| `--bib` | — | `BIB` … | Detect `#bibliography("…bib")` | Read only the supplied `.bib` files. |
| `--unused` | — | — | All entries | Show entries with no recognized citation. |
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

Save the source, then run `check`. On failure, use `file`, `line` and `column` from each diagnostic to fix the source and check again. Review layout warnings on the indicated pages. This example writes a separate `draft.pdf` to keep the submission copy intact.

```powershell
$report = vez check report.typ --layout --json | ConvertFrom-Json
$code = $LASTEXITCODE
$report.diagnostics | Format-Table severity, file, line, column, page, message
if ($code -eq 0) {
    vez compile report.typ -o draft.pdf --json
}
```

**Exit codes** are `0` for success including warnings, `1` for a compilation, file or launch failure, and `2` for incorrect usage. In plain text mode diagnostics go to stderr.

```json
{
  "command": "check",
  "ok": false,
  "file": "C:\\paper\\report.typ",
  "result": null,
  "diagnostics": [
    {
      "severity": "error",
      "message": "unknown variable: total",
      "file": "C:\\paper\\results.typ",
      "line": 12,
      "column": 6,
      "page": null
    }
  ]
}
```

The outer `file` is the supplied path. A diagnostic points to the file responsible. Its `severity` is `error`, `warning`, `help` or `hint`. Lines, Unicode character columns and PDF pages start at 1. Unknown locations are `null`. A layout warning refers to a typeset page.

| Command | `result` on success |
| --- | --- |
| open / preview | `requested` contains the operation name. |
| compile | `output` gives the absolute PDF path. |
| check | `null` by default, or `pages` with `--layout`. |
| inspect | `pages` and a `bookmarks` array with `title` and `page`. Page `0` means no destination. |
| refs | An `entries` array with `file`, `key`, `title` and `used`. |
| outline | A `headings` array with `file`, `line`, `level` and `title`. |
| stats | `pages`, non-whitespace `characters` and runs of letters or digits counted as `words`. |

<a id="limits"></a>
## Interpreting results

- `refs` and `outline` follow literal `include` and `import` paths. They read each file once. Dynamically built paths, headings and citations may be missed. `refs` recognizes `@key`, `#cite(<key>)` and literal keys such as `#cite(label("a/b"))`. Check the source before deleting any entry marked unused.
- The source scan accepts less than 32 MiB across up to 1,500 files and reports up to 20,000 headings. BibTeX files are limited to 8 MiB each and 32 MiB total.
- `stats` reads the first 100,000 PDF text characters per page, including page numbers and references. For languages without spaces between words, use `characters` to estimate length.
- `--layout` looks at the first 60,000 text characters and up to 50,000 drawing objects per page. Equations or decoration can trigger a warning. Compilation times out after 120 seconds and editor requests after 60 seconds.
