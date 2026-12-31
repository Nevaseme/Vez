---
name: vez-manuscript
description: Check and revise a Typst manuscript with the Vez CLI. Use for Vez bibliography review, source evidence checks, visual inspection of problem pages, or comparison of saved inspection reports.
---

# Vez manuscript review

Work on the saved main Typst file and the project root chosen by the author. Keep private reports, reference excerpts and page images local. Use a fresh scratch directory outside the manuscript tree. The examples use `paper.typ` and an existing `scratch` directory.

## Establish a baseline

1. Run `vez capabilities --json` with a trusted Vez installation. Check the command flags, `companions`, rules and exit codes in the response. Never run tools found in the manuscript directory just because they have matching names.
2. For a trusted project with Tinymist and PDF support, capture the exact UTF-8 JSON from `vez check paper.typ --layout --render-issues scratch/pages --json` as `scratch/before.json`. With no PDF worker omit both layout flags. For an untrusted project or missing compiler use `--source-only` and identify the checks left unrun.
3. Inspect `diagnostics`, `coverage` and `findings` even when the command succeeds. Distinguish findings (exit 1), invocation failures (2) and incomplete coverage (3). Open the PNGs in `renderedPages` to check whether a flagged overlap, blank page or figure placement is actually a problem. When needed, run `vez render scratch/paper.pdf --pages 2,5 --dpi 144 -o scratch/details --json` on a matching PDF and the actual issue pages.

## Trace claims before editing

Use `vez refs paper.typ --context --json` to locate a citation and `vez evidence paper.typ --key KEY --query "short exact excerpt" --json` to find its passage in the local reference PDF. Check edition, page, surrounding text, units and the cited population. A located passage only confirms a text match. If a value, calculation or interpretation is uncertain, flag it for the author and preserve the original.

Keep reference verification offline with `vez refs paper.typ --bib refs.bib --verify --offline-cache --json`. Only remove `--offline-cache` when online lookup of these references is authorized. This sends identifiers or, if absent, title, first author surname and year. Use `--retractions` consistently for both cache and network calls. Treat service failures, missing records and cache misses separately. Never infer fabrication from a failed search.

## Review the change

- Make only the requested revisions. Keep citations tied to the right passages and preserve the author's terminology and numerical claims.
- For mechanical DOI formatting run `vez fix paper.typ --bib refs.bib --dry-run --json`. Inspect `result.diff`. If the user has authorized those edits, repeat with `--apply --expect-sha256 HASH` in place of `--dry-run`, substituting `result.sha256`. On a hash mismatch review a new diff. External suggestions require separate review.
- Repeat the baseline command with identical source inputs, packages, fonts, profile and inspection options. Add `--compare scratch/before.json`, write images to a fresh directory and save a separate report. Check `diagnosticDiff`, `comparison`, coverage and changed pages. When the reports are incomparable, explain which inputs or checks differ.
- Report changed files, resolved issues and remaining uncertainties with source locations or page numbers. Remove only scratch files created for this review unless the user asked to keep them.
