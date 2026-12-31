// SPDX-License-Identifier: GPL-3.0-or-later
//! Locate a unique, literal claim in a verified Typst source. Never use a
//! supplied line number or select an arbitrary occurrence of a repeated claim.
use super::{paper_number, paper_project::digest, paper_scan};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::ops::Range;

pub struct Index {
    visible: Vec<Range<usize>>,
    breaks: Vec<usize>,
    joined: Option<String>,
    offsets: Vec<(usize, usize)>,
}

pub struct Claim<'a> {
    pub label: Value,
    pub observed: Option<&'a str>,
    pub identity: String,
    pub paragraph: Range<usize>,
}

impl Index {
    pub fn new(text: &str) -> Result<Self> {
        let scan = paper_scan::with_checks(text, Default::default(), true);
        ensure!(
            scan.fragments.len() <= 200_000
                && scan.paragraphs.len() <= 200_000
                && scan.equations.len() <= 200_000
                && scan.wraps.len() <= 200_000,
            "Source has too many claim locations."
        );
        // Fold only a parsed Space token between two adjacent static prose
        // fragments. Keep offset deltas to point back into the original UTF-8.
        let mut visible: Vec<Range<usize>> = Vec::new();
        let mut offsets = Vec::new();
        let mut joined = None;
        let mut cursor = 0;
        for part in scan.fragments.into_iter().filter(|p| p.kind == "prose") {
            if let Some(last) = visible.last_mut()
                && let Ok(i) = scan.wraps.binary_search_by_key(&last.end, |r| r.start)
                && scan.wraps[i].end == part.start
            {
                let buffer = joined.get_or_insert_with(|| String::with_capacity(text.len()));
                buffer.push_str(&text[cursor..last.end]);
                buffer.push(' ');
                offsets.push((buffer.len(), part.start - buffer.len()));
                cursor = part.start;
                last.end = part.end;
            } else {
                visible.push(part.start..part.end);
            }
        }
        if let Some(buffer) = &mut joined {
            buffer.push_str(&text[cursor..]);
        }
        visible.extend(scan.equations);
        visible.sort_unstable_by_key(|s| s.start);
        let mut breaks = scan.paragraphs;
        breaks.sort_unstable();
        Ok(Self {
            visible,
            breaks,
            joined,
            offsets,
        })
    }

    fn original(&self, offset: usize) -> usize {
        let n = self.offsets.partition_point(|&(end, _)| end <= offset);
        offset + n.checked_sub(1).map_or(0, |i| self.offsets[i].1)
    }

    fn includes(&self, span: &Range<usize>) -> bool {
        let n = self.visible.partition_point(|s| s.start <= span.start);
        n > 0 && self.visible[n - 1].end >= span.end
    }

    pub fn locate<'a>(
        &self,
        text: &'a str,
        path: &str,
        claim: &str,
        selected: Option<&str>,
        qualitative: bool,
    ) -> Result<Claim<'a>, &'static str> {
        let value = if qualitative {
            if claim.chars().any(|c| c.is_numeric()) {
                return Err("qualitative_has_number");
            }
            0..claim.len()
        } else {
            paper_number::select_number(claim, selected).ok_or(if selected.is_some() {
                "claim_number_not_unique"
            } else {
                "claim_not_numeric"
            })?
        };
        let search = self.joined.as_deref().unwrap_or(text);
        let mut at = 0;
        let mut location = None;
        let step = claim.chars().next().ok_or("claim_missing")?.len_utf8();
        while let Some(i) = search[at..].find(claim) {
            let start = at + i;
            let span = self.original(start + value.start)..self.original(start + value.end);
            at = start + step;
            if !self.includes(&(self.original(start)..self.original(start + claim.len())))
                || (!qualitative && !paper_number::complete(text, &span))
            {
                continue;
            }
            if location.replace(span).is_some() {
                return Err("claim_ambiguous");
            }
        }
        let span = location.ok_or("claim_missing")?;
        let index = self.breaks.partition_point(|&b| b <= span.start);
        let first = index.checked_sub(1).map(|i| self.breaks[i]).unwrap_or(0);
        let last = self.breaks.get(index).copied().unwrap_or(text.len());
        let prefix = &text[..span.start];
        let line = 1 + prefix.bytes().filter(|b| *b == b'\n').count();
        let column = 1 + prefix.rsplit('\n').next().unwrap().chars().count();
        Ok(Claim {
            label: json!({"path":path,"start":span.start,"end":span.end,"line":line,"column":column}),
            observed: (!qualitative).then_some(&text[span]),
            paragraph: first..last,
            // Moving a paragraph or correcting its value does not change the
            // identity. Reusing an ID for a different passage requires review.
            identity: if qualitative {
                digest(format!("{path}\0qualitative\0{claim}").as_bytes())
            } else {
                digest(
                    format!("{path}\0{}\0{}", &claim[..value.start], &claim[value.end..])
                        .as_bytes(),
                )
            },
        })
    }
}

pub fn validate(check: &Value) -> Result<(&str, &str)> {
    let path = check["file"]
        .as_str()
        .context("Expected the project-relative source for a claim.")?;
    let claim = check["claim"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 4096 && !s.contains(['\0', '\n', '\r']))
        .context("Expected a short, single-line claim.")?;
    ensure!(
        check.get("anchor").is_none(),
        "Use either a label or a claim."
    );
    Ok((path, claim))
}
