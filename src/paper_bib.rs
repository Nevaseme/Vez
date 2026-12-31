// SPDX-License-Identifier: GPL-3.0-or-later
//! Source-preserving bibliography reader shared by the picker and command line.
//! Never serialize local attachment paths or private notes into a check report.
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::path::Path;

#[path = "paper_bibtex.rs"]
pub(crate) mod bibtex;
#[path = "paper_hayagriva.rs"]
mod hayagriva;

pub const MAX_ENTRIES: usize = 50_000;

#[derive(Default, Debug)]
pub struct Record {
    pub key: String,
    pub kind: String,
    pub title: String,
    pub authors: Vec<String>,
    pub year: String,
    pub venue: String,
    pub volume: String,
    pub issue: String,
    pub pages: String,
    pub doi: String,
    pub pmid: String,
    pub arxiv: String,
    pub url: String,
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub column: usize,
    // Sanitized, keyless BibTeX used only for explicit import in the editor.
    #[allow(dead_code)] // Used only by the editor when importing.
    pub import: String,
}

impl Record {
    #[allow(dead_code)]
    pub fn location(&self, path: &str) -> Value {
        json!({"kind":"entry","path":path,"value":self.key,"start":self.start,
            "end":self.end,"line":self.line,"column":self.column})
    }
    #[allow(dead_code)]
    pub fn metadata(&self) -> Value {
        json!({"key":self.key,"entry_type":self.kind,"title":self.title,
            "authors":self.authors,"year":self.year,"venue":self.venue,"volume":self.volume,
            "issue":self.issue,"pages":self.pages,"doi":self.doi,"pmid":self.pmid,
            "arxiv":self.arxiv,"url":self.url})
    }
}

pub fn supported(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        ["bib", "yml", "yaml"]
            .iter()
            .any(|name| ext.eq_ignore_ascii_case(name))
    })
}

fn clean(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn year(date: &str) -> String {
    date.trim()
        .split(['-', '/', ' '])
        .next()
        .unwrap_or("")
        .to_owned()
}

pub fn doi(text: &str) -> Option<String> {
    let raw = text.trim().trim_end_matches(['.', ',']);
    if raw.len() > 512 {
        return None;
    }
    let normalized = raw.to_ascii_lowercase();
    let value = [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
        "doi:",
    ]
    .iter()
    .find_map(|p| normalized.strip_prefix(p))
    .unwrap_or(&normalized)
    .trim_start();
    let (prefix, suffix) = value.strip_prefix("10.")?.split_once('/')?;
    ((4..=9).contains(&prefix.len())
        && prefix.bytes().all(|c| c.is_ascii_digit())
        && suffix
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._;()/+:".contains(&c))
        && suffix.split('/').all(|s| !matches!(s, "" | "." | "..")))
    .then(|| value.to_owned())
}

pub fn parse(path: &Path, text: &str, import: bool) -> Result<Vec<Record>> {
    parse_with_identifiers(path, text, import, false)
}

// Verification must distinguish missing identifiers from malformed ones before
// report normalization. Only a truly absent identifier permits a title query.
pub(super) fn parse_with_identifiers(
    path: &Path,
    text: &str,
    import: bool,
    keep_raw: bool,
) -> Result<Vec<Record>> {
    ensure!(
        supported(path),
        "Expected a .bib, .yaml or .yml bibliography."
    );
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    ensure!(text.len() <= 32 << 20, "Bibliography exceeds 32 MiB.");
    let mut entries = if path.extension().unwrap().eq_ignore_ascii_case("bib") {
        bibtex::parse(text, import)?
    } else {
        hayagriva::parse(text)?
    };
    let (mut line, mut column, mut cursor) = (1, 1, 0);
    for e in &mut entries {
        ensure!(
            !e.key.is_empty() && e.key.len() <= 512 && !e.key.chars().any(char::is_control),
            "Invalid citation key."
        );
        ensure!(
            e.start >= cursor && e.end >= e.start && text.get(e.start..e.end).is_some(),
            "Invalid bibliography location."
        );
        for ch in text[cursor..e.start].chars() {
            if ch == '\n' {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
        }
        e.line = line;
        e.column = column;
        cursor = e.start;
        if keep_raw {
            e.pmid = e
                .pmid
                .strip_prefix("PMID:")
                .unwrap_or(&e.pmid)
                .trim()
                .to_owned();
            continue;
        }
        e.doi = doi(&e.doi).unwrap_or_default();
        e.pmid = e.pmid.trim_start_matches("PMID:").trim().to_owned();
        if !e.pmid.bytes().all(|b| b.is_ascii_digit()) {
            e.pmid.clear();
        }
        e.arxiv = e
            .arxiv
            .trim_start_matches("arXiv:")
            .trim()
            .to_ascii_lowercase();
        if !e.url.starts_with("https://") && !e.url.starts_with("http://") {
            e.url.clear();
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn abbreviations_unicode_quotes_and_duplicate_keys() -> Result<()> {
        let text = r#"% example
@string{pub = "Science"}
@book(abc, author="Lee, May and Smith, Joe", title={{A} {nested} title},year=2024,
  publisher=PUB # " Press",doi="https://doi.org/10.1234/ABC",file={private.pdf})
@article{abc,title={G{\"o}del and A \& B},date="2020-01-23",eprinttype={arXiv},eprint={2101.12345}}"#;
        let rows = parse(Path::new("refs.bib"), text, true)?;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "A nested title");
        assert_eq!(rows[0].venue, "Science Press");
        assert_eq!(rows[0].authors, ["Lee, May", "Smith, Joe"]);
        assert_eq!(rows[0].doi, "10.1234/abc");
        assert_eq!(rows[0].line, 3);
        assert_eq!(rows[0].column, 1);
        assert!(text[rows[0].start..rows[0].end].ends_with(')'));
        assert!(!rows[0].import.contains("private"));
        assert_eq!(rows[1].title, "Gödel and A & B");
        assert_eq!(rows[1].year, "2020");
        assert_eq!(rows[1].arxiv, "2101.12345");
        assert_eq!(rows[0].key, rows[1].key);
        assert_eq!(
            parse(
                Path::new("refs.bib"),
                &rows[0].import.replacen('{', "{key", 1),
                false
            )?[0]
                .title,
            rows[0].title
        );
        Ok(())
    }
    #[test]
    fn hayagriva_preserves_original_byte_offsets_and_names() -> Result<()> {
        let text = "論文:\r\n  type: Article\r\n  title: {value: 検証}\r\n  author: [{name: Doe, given-name: Jo}, Zed]\r\n  serial-number: {doi: 10.1234/ABC}\r\n  parent: {title: Journal, date: 2019, issue: 3}\r\n論文:\r\n  type: Book\r\n";
        let rows = parse(Path::new("books.yaml"), text, false)?;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "検証");
        assert_eq!(rows[0].authors, ["Doe, Jo", "Zed"]);
        assert_eq!(rows[0].year, "2019");
        assert_eq!(rows[0].venue, "Journal");
        assert_eq!(rows[0].doi, "10.1234/abc");
        assert_eq!(rows[1].start, text.rfind("論文:").unwrap());
        assert_eq!(rows[1].line, 7);
        Ok(())
    }
    #[test]
    fn fail_closed_on_unsafe_expansions() {
        for input in [
            "@string{A=B,B=A}\n@article{x,title=A}",
            "@article{x,title={abc}",
            "@article{x,title=undefined}",
        ] {
            assert!(parse(Path::new("a.bib"), input, false).is_err());
        }
        for input in [
            "a: &a {title: x}\nb: *a",
            "a: {title: x, title: y}",
            "a: !foo {name: a}",
            "---\na: {}\n---\nb: {}",
        ] {
            assert!(parse(Path::new("a.yml"), input, false).is_err());
        }
    }
}
