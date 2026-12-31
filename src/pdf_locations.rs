// SPDX-License-Identifier: GPL-3.0-or-later
//! Only return bookmarks confirmed in the page text, internal destinations
//! and short context around their link rectangles. Never follow URI actions.
use crate::pdf_engine::Page;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) struct Capture {
    pub remaining: usize,
    pub glyphs: Vec<(char, f32, f32)>,
    pending: BTreeMap<usize, Vec<Value>>,
    work: usize,
    pub bookmarks: Vec<Value>,
    pub links: Vec<Value>,
    pub truncated: bool,
}

impl Capture {
    pub fn new(bookmarks: Vec<Value>) -> Self {
        let mut pending = BTreeMap::<_, Vec<_>>::new();
        for item in bookmarks {
            if let Some(n) = item["page"].as_u64().filter(|n| *n > 0) {
                pending.entry(n as usize).or_default().push(item);
            }
        }
        Self {
            remaining: 20_000_000,
            glyphs: Vec::new(),
            pending,
            work: 50_000_000,
            bookmarks: Vec::new(),
            links: Vec::new(),
            truncated: false,
        }
    }

    pub fn finish_page(&mut self, number: usize, page: &Page<'_>) {
        if let Some(entries) = self.pending.remove(&number) {
            let text: String = self.glyphs.iter().map(|g| g.0).collect();
            for entry in entries {
                if text.len() > self.work {
                    self.truncated = true;
                    break;
                }
                self.work -= text.len();
                let title: String = entry["title"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .filter(|c| c.is_alphanumeric())
                    .collect();
                if !title.is_empty() && text.contains(&title) {
                    self.bookmarks.push(entry);
                }
            }
        }
        let glyphs = &self.glyphs;
        let links = page.read_links(false);
        self.truncated |= links.len() == 4096;
        for (l, t, r, b, target) in links {
            if glyphs.len() > self.work || self.links.len() >= 8192 {
                self.truncated = true;
                break;
            }
            self.work -= glyphs.len();
            let Some(index) = target
                .strip_prefix('#')
                .and_then(|s| s.parse::<usize>().ok())
            else {
                continue;
            };
            let mut hits = glyphs
                .iter()
                .enumerate()
                .filter(|(_, (_, x, y))| l <= *x && *x <= r && t <= *y && *y <= b)
                .map(|(i, _)| i);
            let Some(first) = hits.next() else {
                continue;
            };
            let last = hits.next_back().unwrap_or(first);
            let before: String = glyphs[first.saturating_sub(12)..first]
                .iter()
                .map(|g| g.0)
                .collect();
            let after: String = glyphs[last + 1..].iter().take(12).map(|g| g.0).collect();
            self.links.push(json!({"page":number,"target":index+1,"bounds":[l,t,r,b],"before":before,"after":after}));
        }
        self.glyphs.clear();
    }
}
