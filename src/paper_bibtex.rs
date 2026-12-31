// SPDX-License-Identifier: GPL-3.0-or-later
use super::{MAX_ENTRIES, Record, clean, year};
use anyhow::{Context as _, Result, ensure};
use biblatex::{Bibliography, ChunksExt as _, Field, RawBibliography, RawChunk};
use std::{borrow::Cow, collections::BTreeMap};

// Support the parenthesized BibTeX syntax in local libraries while retaining
// the byte offsets for display. Only change outer record delimiters.
pub(crate) fn normalize(text: &str) -> Result<Cow<'_, str>> {
    let mut bytes = Cow::Borrowed(text.as_bytes());
    let mut pos = 0;
    while let Some(i) = text[pos..].find(['@', '%']) {
        pos += i;
        if text.as_bytes()[pos] == b'%' {
            pos += text[pos..].find('\n').unwrap_or(text.len() - pos);
            continue;
        }
        pos += 1;
        let body = text[pos..]
            .trim_start_matches(|c: char| c.is_ascii_alphabetic())
            .trim_start();
        let Some(&open) = body.as_bytes().first().filter(|b| matches!(b, b'(' | b'{')) else {
            continue;
        };
        pos = text.len() - body.len();
        let from = pos;
        let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
        pos += 1;
        while pos < text.len() {
            let b = text.as_bytes()[pos];
            pos += 1;
            if escaped {
                escaped = false;
                continue;
            }
            match b {
                b'\\' => escaped = true,
                b'"' if depth == 0 => quoted = !quoted,
                b'{' => depth += 1,
                b'}' if depth > 0 => depth -= 1,
                b')' | b'}'
                    if !quoted && depth == 0 && b == if open == b'(' { b')' } else { b'}' } =>
                {
                    if open == b'(' {
                        bytes.to_mut()[from] = b'{';
                        bytes.to_mut()[pos - 1] = b'}';
                    }
                    break;
                }
                _ => {}
            }
        }
        ensure!(pos - from <= 512 << 10, "BibTeX entry exceeds 512 KiB.");
    }
    Ok(match bytes {
        Cow::Borrowed(_) => Cow::Borrowed(text),
        Cow::Owned(v) => Cow::Owned(String::from_utf8(v)?),
    })
}

// Resolve @string without allowing recursive references or exponential
// allocations. Do not pass unresolved alias graphs to the library.
fn expand<'s>(
    input: &Field<'s>,
    aliases: &BTreeMap<String, &Field<'s>>,
    out: &mut Field<'s>,
    depth: usize,
    budget: &mut usize,
) -> Result<()> {
    ensure!(depth < 20, "Recursive or overly deep @string definition.");
    for chunk in input {
        *budget = budget
            .checked_sub(16)
            .context("Too many bibliography fragments.")?;
        match chunk.v {
            RawChunk::Normal(raw) => {
                *budget = budget
                    .checked_sub(raw.len())
                    .context("Expanded bibliography is too large.")?;
                out.push(chunk.clone());
            }
            RawChunk::Abbreviation(name) => {
                if let Some(field) = aliases.get(&name.to_ascii_lowercase()) {
                    expand(field, aliases, out, depth + 1, budget)?;
                } else {
                    ensure!(
                        [
                            "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct",
                            "nov", "dec"
                        ]
                        .iter()
                        .any(|s| name.eq_ignore_ascii_case(s)),
                        "Unknown BibTeX abbreviation."
                    );
                    out.push(chunk.clone());
                }
            }
        }
    }
    Ok(())
}

pub(super) fn parse(text: &str, import: bool) -> Result<Vec<Record>> {
    let body = normalize(text)?;
    let data = RawBibliography::parse(&body).context("Invalid BibTeX.")?;
    ensure!(
        data.entries.len() <= MAX_ENTRIES && data.abbreviations.len() <= 8192,
        "Too many bibliography entries."
    );
    let aliases = data
        .abbreviations
        .iter()
        .map(|x| (x.key.v.to_ascii_lowercase(), &x.value.v))
        .collect();
    let mut rows = Vec::with_capacity(data.entries.len());
    let mut budget = 64usize << 20;
    // Decode one entry at a time. This keeps duplicate keys and their source
    // locations, even when another record has already defined the same key.
    for mut raw in data.entries {
        let start = raw.span.start;
        let end = raw.span.end + 1;
        let kind = raw.v.kind.v.to_ascii_lowercase();
        raw.v.fields.retain(|p| {
            !matches!(
                p.key.v.to_ascii_lowercase().as_str(),
                "file"
                    | "local-url"
                    | "attachment"
                    | "attachments"
                    | "pdf"
                    | "bdsk-file-1"
                    | "bdsk-file-2"
            )
        });
        let mut inherited = String::new();
        for pair in &mut raw.v.fields {
            let mut chunks = Vec::new();
            expand(&pair.value.v, &aliases, &mut chunks, 0, &mut budget)?;
            if matches!(
                pair.key.v.to_ascii_lowercase().as_str(),
                "crossref" | "xdata"
            ) && import
            {
                inherited.push_str(",\n  ");
                inherited.push_str(&body[pair.key.span.start..pair.value.span.end]);
            }
            pair.value.v = chunks;
        }
        // Cross-record inheritance is resolved by the typesetter. Do not
        // follow possibly cyclic crossref or xdata chains during inspection.
        raw.v
            .fields
            .retain(|p| !matches!(p.key.v.to_ascii_lowercase().as_str(), "crossref" | "xdata"));
        let book = Bibliography::from_raw(RawBibliography {
            entries: vec![raw],
            abbreviations: vec![],
            preamble: String::new(),
        })
        .context("Invalid BibTeX field.")?;
        let entry = book.iter().next().context("Missing BibTeX entry.")?;
        let field = |names: &[&str]| {
            names
                .iter()
                .find_map(|name| entry.get(name))
                .map(|chunks| clean(&chunks.format_verbatim()))
                .unwrap_or_default()
        };
        let mut raw = String::new();
        if import {
            raw = format!("@{kind}{{{inherited}");
            for (key, value) in &entry.fields {
                if key == "url" && value.format_verbatim().to_lowercase().starts_with("file:") {
                    continue;
                }
                raw.push_str(&format!(
                    ",\n  {key} = {}",
                    value.to_biblatex_string(matches!(key.as_str(), "url" | "doi" | "eprint"))
                ));
            }
            raw.push_str("\n}");
        }
        let archive = field(&["archiveprefix", "eprinttype"]);
        let eprint = field(&["eprint"]);
        let identifier = |name: &str| {
            if archive.eq_ignore_ascii_case(name) {
                eprint.clone()
            } else {
                field(&[name])
            }
        };
        let authors = field(&["author", "editor"])
            .split(" and ")
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        rows.push(Record {
            key: entry.key.clone(),
            kind,
            title: field(&["title"]),
            authors,
            year: year(&field(&["year", "date"])),
            venue: field(&[
                "journaltitle",
                "journal",
                "booktitle",
                "publisher",
                "institution",
                "school",
            ]),
            volume: field(&["volume"]),
            issue: field(&["issue", "number"]),
            pages: field(&["pages"]),
            doi: field(&["doi"]),
            pmid: identifier("pmid"),
            arxiv: identifier("arxiv"),
            url: field(&["url"]),
            start,
            end,
            import: raw,
            ..Record::default()
        });
    }
    Ok(rows)
}
