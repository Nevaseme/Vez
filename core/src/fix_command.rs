// SPDX-License-Identifier: GPL-3.0-or-later
//! One local bibliography per transaction. Only literal DOI spellings are
//! eligible. The network cache is not trusted as a source of replacement text.
use crate::{
    bib_files::{self, Library},
    paper_bib, paper_project, preview_root,
};
use anyhow::{Context, Result, bail, ensure};
use biblatex::{RawBibliography, RawChunk};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io::Write,
    ops::Range,
    path::{Path, PathBuf},
};

pub const CODES: [&str; 2] = ["VEZ_DOI_URL", "VEZ_DOI_LINK"];

struct Edit {
    entry: usize,
    range: Range<usize>,
    code: usize,
    replacement: String,
}

fn corrected(value: &str, code: usize) -> Option<String> {
    // Keep the exact suffix, even its case. Trailing punctuation is ambiguous.
    let normalized = paper_bib::doi(value)?;
    if !value.is_ascii() || value.ends_with(['.', ',']) || value.contains(char::is_whitespace) {
        return None;
    }
    let lower = value.to_ascii_lowercase();
    let prefix = [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
    ]
    .into_iter()
    .find(|prefix| lower.starts_with(prefix))?;
    let id = &value[prefix.len()..];
    if !id.eq_ignore_ascii_case(&normalized) {
        return None;
    }
    let to = if code == 0 {
        id.to_owned()
    } else {
        format!("https://doi.org/{id}")
    };
    (value != to).then_some(to)
}

fn plan(library: &Library, enabled: [bool; 2]) -> Result<Vec<Edit>> {
    let source = library.text.trim_start_matches('\u{feff}');
    let bom = library.text.len() - source.len();
    let mut edits = Vec::new();
    let mut consider = |i: usize, code: usize, at: usize, value: &str| {
        let row = &library.entries[i];
        let field = if code == 0 { &row.doi } else { &row.url };
        if !enabled[code] || value != field || source.get(at..at + value.len()) != Some(value) {
            return;
        }
        if let Some(replacement) = corrected(value, code) {
            edits.push(Edit {
                entry: i,
                range: (at + bom)..(at + bom + value.len()),
                code,
                replacement,
            });
        }
    };
    if library
        .path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("bib"))
    {
        let normalized = paper_bib::bibtex::normalize(source)?;
        let raw = RawBibliography::parse(&normalized)?;
        ensure!(
            raw.entries.len() == library.entries.len(),
            "Bibliography changed during parsing"
        );
        for (i, entry) in raw.entries.iter().enumerate() {
            for (code, field) in ["doi", "url"].iter().enumerate() {
                let mut fields = entry
                    .v
                    .fields
                    .iter()
                    .filter(|pair| pair.key.v.eq_ignore_ascii_case(field));
                let Some(pair) = fields.next() else { continue };
                if fields.next().is_some() || pair.value.v.len() != 1 {
                    continue;
                }
                let chunk = &pair.value.v[0];
                if let RawChunk::Normal(value) = chunk.v {
                    consider(i, code, chunk.span.start, value);
                }
            }
        }
    } else {
        // Restrict YAML to plain or singly quoted one-line scalar fields. A
        // second parse below proves that the intended field actually changed.
        for (i, row) in library.entries.iter().enumerate() {
            let block = &source[row.start..row.end];
            for (code, field, value) in [(0, "doi:", &row.doi), (1, "url:", &row.url)] {
                if value.is_empty() || block.match_indices(value).take(2).count() != 1 {
                    continue;
                }
                let mut base = row.start;
                for line in block.split_inclusive('\n') {
                    if let Some(raw) = line.trim().strip_prefix(field) {
                        let raw = raw.trim();
                        let s = raw
                            .strip_prefix('"')
                            .and_then(|v| v.strip_suffix('"'))
                            .or_else(|| raw.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                            .unwrap_or(raw);
                        if s == value
                            && let Some(offset) = line.find(s)
                        {
                            consider(i, code, base + offset, s)
                        }
                    }
                    base += line.len();
                }
            }
        }
    }
    edits.sort_by_key(|edit| edit.range.start);
    ensure!(edits.len() <= 10000, "Too many changes");
    Ok(edits)
}

fn line(out: &mut String, marker: char, s: &str) {
    out.push(marker);
    out.push_str(s);
    if !s.ends_with('\n') {
        out.push_str("\n\\ No newline at end of file\n");
    }
}

fn unified(path: &str, before: &str, after: &str) -> Result<String> {
    if before == after {
        return Ok(String::new());
    }
    ensure!(
        before.bytes().filter(|&b| b == b'\n').count() <= 500_000,
        "Too many lines for a safe diff"
    );
    let old: Vec<_> = before.split_inclusive('\n').collect();
    let new: Vec<_> = after.split_inclusive('\n').collect();
    ensure!(old.len() == new.len(), "Unexpected newline change");
    let mut hunks: Vec<Range<usize>> = Vec::new();
    for i in 0..old.len() {
        if old[i] == new[i] {
            continue;
        }
        let start = i.saturating_sub(3);
        let end = (i + 4).min(old.len());
        if let Some(previous) = hunks.last_mut()
            && previous.end >= start
        {
            previous.end = end;
        } else {
            hunks.push(start..end);
        }
    }
    let mut out = String::new();
    if !hunks.is_empty() {
        out.push_str(&format!("--- a/{path}\n+++ b/{path}\n"))
    }
    for hunk in hunks {
        let start = hunk.start + 1;
        let count = hunk.len();
        out.push_str(&format!("@@ -{start},{count} +{start},{count} @@\n"));
        let mut i = hunk.start;
        while i < hunk.end {
            if old[i] == new[i] {
                line(&mut out, ' ', old[i]);
                i += 1;
                continue;
            }
            let from = i;
            while i < hunk.end && old[i] != new[i] {
                line(&mut out, '-', old[i]);
                i += 1;
            }
            for s in &new[from..i] {
                line(&mut out, '+', s)
            }
        }
    }
    Ok(out)
}

fn render(library: &Library, edits: &[Edit]) -> Result<String> {
    let mut text = String::with_capacity(library.text.len());
    let mut cursor = 0;
    for edit in edits {
        ensure!(cursor <= edit.range.start, "Overlapping edits");
        text.push_str(&library.text[cursor..edit.range.start]);
        text.push_str(&edit.replacement);
        cursor = edit.range.end;
    }
    text.push_str(&library.text[cursor..]);
    if edits.is_empty() {
        return Ok(text);
    }
    let parsed = paper_bib::parse_with_identifiers(&library.path, &text, false, true)?;
    ensure!(
        parsed.len() == library.entries.len(),
        "Bibliography structure changed"
    );
    let mut changes = edits.iter().peekable();
    for (i, (old, new)) in library.entries.iter().zip(parsed).enumerate() {
        let mut expected = old.metadata();
        while changes.peek().is_some_and(|e| e.entry == i) {
            let e = changes.next().unwrap();
            expected[if e.code == 0 { "doi" } else { "url" }] = json!(e.replacement);
        }
        ensure!(
            expected == new.metadata(),
            "Edit affects another field. Review the bibliography manually."
        );
    }
    ensure!(changes.next().is_none(), "Unverified edits");
    Ok(text)
}

fn apply(root: &Path, library: &Library, after: &str) -> Result<()> {
    let path = &library.path;
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file() && !meta.permissions().readonly() && preview_root::plain(root, path),
        "Expected a writable bibliography"
    );
    #[cfg(unix)]
    ensure!(
        std::os::unix::fs::MetadataExt::nlink(&meta) == 1,
        "Refusing to replace a hard link"
    );
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().context("Missing parent directory")?)?;
    tmp.write_all(after.as_bytes())?;
    tmp.as_file().set_permissions(meta.permissions())?;
    tmp.as_file().sync_all()?;
    ensure!(
        preview_root::plain(root, path)
            && path.is_file()
            && paper_project::digest(&paper_project::read_file(path, 32 << 20)?) == library.sha256,
        "Bibliography changed since inspection. Run fix --dry-run again."
    );
    tmp.persist(path)?;
    Ok(())
}

pub fn dispatch(args: &[String]) -> Result<(PathBuf, Value, bool)> {
    let mut iter = args.iter();
    let (mut source, mut root, mut bib, mut apply_mode, mut only, mut expected) =
        (None, None, None, None, None, None);
    let (mut json, mut positional) = (false, false);
    while let Some(arg) = iter.next() {
        let mut value = || {
            iter.next()
                .filter(|s| !s.is_empty() && !s.starts_with("--"))
                .context("Missing option value")
        };
        match if positional { "" } else { arg.as_str() } {
            "--" => positional = true,
            "--json" if !json => json = true,
            "--root" if root.is_none() => root = Some(Path::new(value()?).canonicalize()?),
            "--bib" if bib.is_none() => bib = Some(std::path::absolute(value()?)?),
            "--apply" | "--dry-run" if apply_mode.is_none() => apply_mode = Some(arg == "--apply"),
            "--expect-sha256" if expected.is_none() => expected = Some(value()?),
            "--only" if only.is_none() => only = Some(value()?),
            s if s.starts_with('-') => bail!("Unknown or repeated fix option: {arg}"),
            _ if source.is_none() && !arg.is_empty() => {
                source = Some(Path::new(arg).canonicalize()?)
            }
            _ => bail!("Expected one source file"),
        }
    }
    let write = apply_mode.unwrap_or(false);
    ensure!(
        expected.is_none() || write,
        "--expect-sha256 requires --apply"
    );
    let mut enabled = [true; 2];
    if let Some(list) = only {
        let mut seen = BTreeSet::new();
        enabled.fill(false);
        for code in list.split(',') {
            let index = CODES
                .iter()
                .position(|c| *c == code)
                .context("Unknown fix code")?;
            ensure!(seen.insert(code), "Duplicate fix code");
            enabled[index] = true;
        }
    }
    let main = source.context("Missing path")?;
    let root = root
        .as_deref()
        .or(main.parent())
        .context("Missing project root")?;
    let explicit = bib.into_iter().collect::<Vec<_>>();
    let library = bib_files::read(root, &main, &explicit)?
        .pop()
        .context("Missing bibliography")?;
    if let Some(hash) = expected {
        ensure!(
            hash.eq_ignore_ascii_case(&library.sha256),
            "Reviewed SHA-256 does not match"
        )
    }
    let edits = plan(&library, enabled)?;
    let after = render(&library, &edits)?;
    let diff = unified(&library.relative, &library.text, &after)?;
    let applied = write && !edits.is_empty();
    let result = json!({"file":library.relative,"sha256":library.sha256,"afterSha256":paper_project::digest(after.as_bytes()),
        "applied":applied,"diff":diff,"edits":edits.iter().map(|e|json!({"code":CODES[e.code],
          "key":library.entries[e.entry].key,"start":e.range.start,"end":e.range.end,"replacement":e.replacement})).collect::<Vec<_>>()});
    if applied {
        apply(root, &library, &after)?;
    }
    Ok((main, result, json))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_save_survives_apply_and_temporary_file_is_cleaned_up() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let main = root.join("main.typ");
        let bib = root.join("library.bib");
        std::fs::write(&main, "= Test")?;
        std::fs::write(&bib, "@article{k,doi={https://doi.org/10.1234/abc}}")?;
        let snapshot = bib_files::read(root, &main, &[])?.pop().unwrap();
        let edits = plan(&snapshot, [true, true])?;
        let after = render(&snapshot, &edits)?;
        std::fs::write(&bib, "@article{k,title={New edition}}")?;
        assert!(apply(root, &snapshot, &after).is_err());
        assert_eq!(
            std::fs::read_to_string(&bib)?,
            "@article{k,title={New edition}}"
        );
        assert_eq!(std::fs::read_dir(root)?.count(), 2);
        Ok(())
    }

    #[test]
    fn ambiguous_syntax_and_non_doi_hosts_are_skipped() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let main = root.join("main.typ");
        std::fs::write(&main, "= Test")?;
        std::fs::write(
            root.join("refs.bib"),
            r#"@string{prefix = "https://doi.org/"}
@article{a,doi=prefix # "10.1234/abc", url={http://example.org/10.1234/abc}}
@article{b,doi="https://doi.org/10.1234/abc.",title={https://doi.org/10.1234/abc}}"#,
        )?;
        let snapshot = bib_files::read(root, &main, &[])?.pop().unwrap();
        assert!(plan(&snapshot, [true, true])?.is_empty());
        Ok(())
    }
}
