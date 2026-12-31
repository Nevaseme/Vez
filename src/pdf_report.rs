// SPDX-License-Identifier: GPL-3.0-or-later
//! Bounded, read-only reports for the CLI. Emit a single result only after
//! the whole document has been visited and its file stamp rechecked.
use super::{Document, Engine, Handle, Ptr};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path, ptr::null_mut};
use unicode_general_category::{GeneralCategory as Cat, get_general_category};

#[derive(Default)]
struct Outline {
    seen: HashSet<Ptr>,
    entries: Vec<Value>,
    bytes: usize,
}

impl Outline {
    fn walk(&mut self, doc: &Document<'_>, parent: Ptr, level: usize) -> Result<()> {
        let api = doc.api;
        let raw = doc.handle.0;
        // SAFETY: bookmark, action and destination handles are borrowed from
        // this open document. Inspect local destinations only, never run actions.
        unsafe {
            let mut node = (api.FPDFBookmark_GetFirstChild)(raw, parent);
            while !node.is_null() {
                ensure!(
                    level <= 32 && self.seen.len() < 8192,
                    "PDF bookmark limit exceeded"
                );
                ensure!(self.seen.insert(node), "Repeated or cyclic PDF bookmark");
                let size = (api.FPDFBookmark_GetTitle)(node, null_mut(), 0);
                ensure!(
                    (2..=2048).contains(&size) && size.is_multiple_of(2),
                    "Invalid or oversized bookmark title"
                );
                if size > 2 {
                    self.bytes += size as usize;
                    ensure!(self.bytes <= 4 << 20, "PDF bookmark titles exceed 4 MiB");
                    let mut title = vec![0u16; size as usize / 2];
                    ensure!(
                        (api.FPDFBookmark_GetTitle)(node, title.as_mut_ptr(), size) == size
                            && title.pop() == Some(0),
                        "Cannot read bookmark title"
                    );
                    for unit in &mut title {
                        *unit = u16::from_le(*unit);
                    }
                    let title = String::from_utf16(&title)?;
                    let mut dest = (api.FPDFBookmark_GetDest)(raw, node);
                    if dest.is_null() {
                        let action = (api.FPDFBookmark_GetAction)(node);
                        if !action.is_null() && (api.FPDFAction_GetType)(action) == 1 {
                            dest = (api.FPDFAction_GetDest)(raw, action);
                        }
                    }
                    let mut page = 0;
                    if !dest.is_null() {
                        let index = (api.FPDFDest_GetDestPageIndex)(raw, dest);
                        if index >= 0 && (index as usize) < doc.count {
                            page = index + 1;
                        }
                    }
                    self.entries.push(json!({"title":title.trim(),"page":page}));
                }
                self.walk(doc, node, level + 1)?;
                node = (api.FPDFBookmark_GetNextSibling)(raw, node);
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Stats {
    characters: u64,
    words: u64,
}

impl Stats {
    // Match the earlier reader's non-whitespace scalar count and runs of
    // UTF-16 letters / decimal digits. Do not break Japanese into dictionary words.
    fn page(&mut self, values: impl Iterator<Item = u32>) -> Result<()> {
        let mut in_word = false;
        let mut high = None::<u32>;
        for code in values {
            let value = if let Some(first) = high.take() {
                ensure!(
                    (0xdc00..=0xdfff).contains(&code),
                    "Invalid PDF surrogate pair"
                );
                0x10000u32 + ((first - 0xd800) << 10) + code - 0xdc00
            } else if (0xd800..=0xdbff).contains(&code) {
                high = Some(code);
                continue;
            } else {
                code
            };
            if value == 0 {
                continue;
            }
            let ch = char::from_u32(value).context("Invalid PDF character")?;
            self.characters += u64::from(!ch.is_whitespace());
            let next = if ch.is_ascii() {
                ch.is_ascii_alphanumeric()
            } else {
                value <= 0xffff
                    && matches!(
                        get_general_category(ch),
                        Cat::UppercaseLetter
                            | Cat::LowercaseLetter
                            | Cat::TitlecaseLetter
                            | Cat::ModifierLetter
                            | Cat::OtherLetter
                            | Cat::DecimalNumber
                    )
            };
            self.words += u64::from(next && !in_word);
            in_word = next;
        }
        ensure!(high.is_none(), "Incomplete PDF surrogate pair");
        Ok(())
    }
}

fn scan(doc: &Document<'_>, layout: bool) -> Result<Stats> {
    ensure!(doc.count <= 4096, "PDF exceeds 4096 pages for this check");
    let mut stats = Stats::default();
    let api = doc.api;
    let mut total = 0u64;
    for index in 0..doc.count {
        let page = doc.page(index)?;
        // SAFETY: text is held only for this page; character indices are
        // validated against PDFium's count before iteration.
        unsafe {
            let text = (api.FPDFText_LoadPage)(page.handle.0);
            ensure!(!text.is_null(), "Cannot extract text on page {}", index + 1);
            let _guard = Handle(text, api.FPDFText_ClosePage);
            let count = (api.FPDFText_CountChars)(text);
            let limit = if layout { 60_000 } else { 100_000 };
            ensure!(
                (0..=limit).contains(&count),
                "Invalid or excessive text on page {}",
                index + 1
            );
            total += count as u64;
            ensure!(total <= 20_000_000, "PDF text exceeds 20 million glyphs");
            if layout {
                // The interactive inspector limits per-page work. Reject
                // over-limit inputs here before returning an incomplete report.
                let n = (api.FPDFPage_CountObjects)(page.handle.0);
                ensure!(
                    (0..=50_000).contains(&n),
                    "Invalid or excessive objects on page {}",
                    index + 1
                );
            } else {
                stats.page((0..count).map(|i| (api.FPDFText_GetUnicode)(text, i)))?;
            }
        }
    }
    Ok(stats)
}

pub fn read(engine: &Engine, path: &Path, kind: &str) -> Result<Vec<u8>> {
    ensure!(
        matches!(
            kind,
            "inspect" | "layout" | "stats" | "manuscript" | "sizes"
        ),
        "Invalid PDF report type"
    );
    with_file(engine, path, |doc| {
        if kind == "stats" {
            let counts = scan(doc, false)?;
            return anyhow::Ok(
                json!({"pages":doc.count,"characters":counts.characters,"words":counts.words}),
            );
        }
        if kind == "sizes" {
            ensure!(doc.count <= 4096, "Too many pages for inspection");
            let mut sizes = Vec::with_capacity(doc.count);
            for i in 0..doc.count {
                let page = doc.page(i)?;
                sizes.push([page.width, page.height]);
            }
            return Ok(json!({"pages":doc.count,"pageSizes":sizes}));
        }
        let mut outline = Outline::default();
        outline.walk(doc, null_mut(), 0)?;
        if kind == "manuscript" {
            return crate::pdf_inspect::manuscript(doc, outline.entries);
        }
        let mut result = json!({"pages":doc.count,"bookmarks":outline.entries});
        if kind == "layout" {
            scan(doc, true)?;
            result["issues"] = serde_json::from_slice(&crate::pdf_inspect::inspect(doc)?)?;
        }
        Ok(result)
    })
}

pub(crate) fn with_file(
    engine: &Engine,
    path: &Path,
    inspect: impl FnOnce(&Document<'_>) -> Result<Value>,
) -> Result<Vec<u8>> {
    let file = crate::open(path)?;
    let meta = file.metadata()?;
    ensure!(meta.is_file(), "Expected a PDF file");
    let modified = meta.modified()?;
    let result = engine.with_file(&file, meta.len(), inspect)?;
    let now = path.metadata()?;
    ensure!(
        now.len() == meta.len() && now.modified()? == modified,
        "PDF changed while inspecting it"
    );
    let data = serde_json::to_vec(&result)?;
    ensure!(
        data.len() <= crate::MAX_META,
        "PDF report exceeds size limit"
    );
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_count_nonwhite_scalars_and_runs_per_page() -> Result<()> {
        let mut stats = Stats::default();
        stats.page(" A²B 日本語🧪\r\n42".chars().map(u32::from))?;
        stats.page("C".chars().map(u32::from))?;
        assert_eq!((stats.characters, stats.words), (10, 5));
        stats.page([0xd83e, 0xddea].into_iter())?;
        assert_eq!((stats.characters, stats.words), (11, 5));
        assert!(stats.page([0xd83e].into_iter()).is_err());
        Ok(())
    }
}
