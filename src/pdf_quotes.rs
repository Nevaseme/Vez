// SPDX-License-Identifier: GPL-3.0-or-later
//! Author-requested local PDF excerpts. Match only on one page, with bounded
//! working storage. No OCR, network, embedded links, scripts or fuzzy matches.
#[path = "paper_boundary.rs"]
mod boundary;
use super::{Bounds, Document, Handle, Page};
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const PAGE_LIMIT: usize = 100_000;
const DOCUMENT_LIMIT: usize = 20_000_000;
const MAX_MATCHES: usize = 32;

#[derive(Default)]
struct Text {
    normalized: String,
    // Normalized UTF-8 offsets map back to glyph bounds in PDF points.
    positions: Vec<(usize, Option<Bounds>)>,
    unknown: bool,
}

impl Text {
    fn push(&mut self, ch: char, bounds: Option<Bounds>) {
        if matches!(ch, '\u{ad}' | '\u{200b}' | '\u{feff}') {
            return;
        }
        let ch = if ch.is_whitespace() {
            if self.normalized.is_empty() || self.normalized.ends_with(' ') {
                return;
            }
            ' '
        } else if ch == '\0' || ch == char::REPLACEMENT_CHARACTER {
            self.unknown = true;
            char::REPLACEMENT_CHARACTER
        } else {
            ch
        };
        self.positions.push((self.normalized.len(), bounds));
        match ch {
            'ﬀ' => self.normalized.push_str("ff"),
            'ﬁ' => self.normalized.push_str("fi"),
            'ﬂ' => self.normalized.push_str("fl"),
            'ﬃ' => self.normalized.push_str("ffi"),
            'ﬄ' => self.normalized.push_str("ffl"),
            '−' => self.normalized.push('-'),
            c => self.normalized.push(c),
        }
    }

    fn extract(page: &Page<'_>, budget: &mut usize) -> Result<Self> {
        let api = page.doc.api;
        let mut text = Self::default();
        // SAFETY: The guard releases this page's text before the page itself.
        // Read only indexes from PDFium's own validated glyph count.
        unsafe {
            let raw = (api.FPDFText_LoadPage)(page.handle.0);
            ensure!(!raw.is_null(), "Cannot read PDF text.");
            let _guard = Handle(raw, api.FPDFText_ClosePage);
            let count = (api.FPDFText_CountChars)(raw);
            ensure!(
                (0..=PAGE_LIMIT as i32).contains(&count),
                "PDF page text limit."
            );
            *budget = budget
                .checked_sub(count as usize)
                .context("PDF text limit.")?;
            text.positions.reserve(count as usize);
            let mut i = 0;
            while i < count {
                let mut code = (api.FPDFText_GetUnicode)(raw, i);
                let (mut l, mut r, mut b, mut t) = (0., 0., 0., 0.);
                let ok = (api.FPDFText_GetCharBox)(raw, i, &mut l, &mut r, &mut b, &mut t) != 0;
                i += 1;
                if (0xd800..=0xdbff).contains(&code) && i < count {
                    let low = (api.FPDFText_GetUnicode)(raw, i);
                    if (0xdc00..=0xdfff).contains(&low) {
                        code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                        i += 1;
                    }
                }
                let (width, height) = (page.width as f64, page.height as f64);
                let rect = [
                    l.max(0.),
                    (height - t).max(0.),
                    r.min(width),
                    (height - b).min(height),
                ];
                let valid = ok
                    && [l, b, r, t].iter().all(|v| v.is_finite())
                    && rect[0] < rect[2]
                    && rect[1] < rect[3];
                text.push(
                    char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER),
                    valid.then_some(rect),
                );
            }
        }
        Ok(text)
    }

    fn bounds(&self, start: usize, end: usize) -> Option<Bounds> {
        let index = self
            .positions
            .partition_point(|(at, _)| *at <= start)
            .saturating_sub(1);
        let mut hits = self.positions[index..]
            .iter()
            .take_while(|(i, _)| *i < end)
            .filter_map(|(_, r)| *r);
        let mut rect = hits.next()?;
        for [l, t, r, b] in hits {
            rect = [
                rect[0].min(l),
                rect[1].min(t),
                rect[2].max(r),
                rect[3].max(b),
            ];
        }
        Some(rect.map(|n| (n * 100.).round() / 100.))
    }

    fn find(&self, key: &str, page: usize, search: bool) -> Value {
        let mut at = 0;
        let mut lacks_bounds = false;
        while let Some(index) = self.normalized[at..].find(key) {
            let start = at + index;
            let end = start + key.len();
            let before = &self.normalized[..start];
            let after = &self.normalized[end..];
            at = start + key.chars().next().unwrap().len_utf8();
            if !search && !boundary::whole(before, key, after) {
                continue;
            }
            let Some(bounds) = self.bounds(start, end) else {
                lacks_bounds = true;
                continue;
            };
            let mut hit = json!({"page":page,"status":"found","pdfBounds":bounds});
            if search {
                let left = before.char_indices().rev().nth(79).map_or(0, |(i, _)| i);
                let right = after.char_indices().nth(80).map_or(after.len(), |(i, _)| i);
                hit["quote"] = json!(self.normalized[left..end + right].trim());
                hit["match"] = json!(&self.normalized[start..end]);
            }
            return hit;
        }
        let status = if self
            .normalized
            .trim_matches([' ', char::REPLACEMENT_CHARACTER])
            .is_empty()
        {
            "pdf_no_text_layer"
        } else if self.unknown || lacks_bounds {
            "pdf_text_incomplete"
        } else {
            "quote_not_in_pdf"
        };
        json!({"page":page,"status":status})
    }
}

fn normalize(value: &Value) -> Result<String> {
    let query = value
        .as_str()
        .filter(|s| s.len() <= 4096)
        .context("Expected a short PDF excerpt.")?;
    let mut text = Text::default();
    for c in query.chars() {
        text.push(c, None);
    }
    let key = text.normalized.trim();
    ensure!(!key.is_empty() && !text.unknown, "Invalid PDF excerpt.");
    Ok(key.to_owned())
}

pub(crate) fn inspect(doc: &Document<'_>, request: &Value) -> Result<Value> {
    let mut budget = DOCUMENT_LIMIT;
    if request["query"].is_string() {
        let query = normalize(&request["query"])?;
        ensure!(doc.count <= 4096, "Too many pages to search.");
        let mut results = Vec::new();
        let mut scanned = 0;
        let mut empty = 0;
        let mut incomplete = 0;
        for n in 1..=doc.count {
            let page = doc.page(n - 1)?;
            let text = Text::extract(&page, &mut budget)?;
            let hit = text.find(&query, n, true);
            scanned = n;
            match hit["status"].as_str() {
                Some("found") => results.push(hit),
                Some("pdf_no_text_layer") => empty += 1,
                Some("pdf_text_incomplete") => incomplete += 1,
                _ => {}
            }
            if results.len() == MAX_MATCHES {
                break;
            }
        }
        return Ok(
            json!({"pages":doc.count,"scanned":scanned,"noTextPages":empty,
            "incompletePages":incomplete,"truncated":scanned<doc.count,"matches":results}),
        );
    }
    let items = request["requests"]
        .as_array()
        .context("Expected a list of excerpts.")?;
    ensure!((1..=512).contains(&items.len()), "Too many excerpts.");
    let mut pages = BTreeMap::new();
    let mut results = vec![Value::Null; items.len()];
    for (i, item) in items.iter().enumerate() {
        let n = item["page"].as_u64().context("Expected a page.")?;
        if n == 0 || n > doc.count as u64 {
            results[i] = json!({"page":n,"status":"pdf_page_missing"});
            continue;
        }
        pages
            .entry(n as usize)
            .or_insert_with(Vec::new)
            .push((i, normalize(&item["quote"])?));
    }
    for (n, queries) in pages {
        let page = doc.page(n - 1)?;
        let text = Text::extract(&page, &mut budget)?;
        for (i, query) in queries {
            results[i] = text.find(&query, n, false);
        }
    }
    Ok(json!({"pages":doc.count,"results":results}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpts_map_normalized_ligatures_newlines_and_signs_to_original_boxes() {
        let mut text = Text::default();
        assert_eq!(text.find("X", 2, false)["status"], "pdf_no_text_layer");
        for (i, c) in " 例🧪\nﬂow: −1.3  ％".chars().enumerate() {
            let x = i as f64;
            text.push(c, Some([x, 1., x + 1., 9.]));
        }
        let result = text.find("例🧪 flow: -1.3 ％", 2, false);
        assert_eq!(result["status"], "found");
        assert_eq!(result["pdfBounds"][0], 1.);
        assert_eq!(result["pdfBounds"][2], 16.);
        assert_eq!(text.find("1.3", 2, false)["status"], "quote_not_in_pdf");
        assert_eq!(text.find("1.3", 2, true)["page"], 2);
        assert!(!boundary::whole("3", "1.3", " times"));
        assert!(!boundary::whole(" ", "1.3", "e-3"));
        assert!(!boundary::whole(" ", "1.3", "4"));
        assert!(!boundary::whole(" ", "1.3", "%"));
    }
}
