// SPDX-License-Identifier: GPL-3.0-or-later
//! Internal PDF destinations have no Typst label names. Match each source
//! reference by its adjacent literal text, never by ordinal position alone.
use super::paper_scan::Item;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

type Position = (String, usize);
type Context = (String, String);

#[derive(Default)]
pub struct Hints {
    pub fonts: BTreeSet<String>,
    figures: BTreeSet<Position>,
    dynamic: BTreeSet<Position>,
    references: BTreeMap<Position, Context>,
}

fn position(item: &Value) -> Position {
    (
        item["path"].as_str().unwrap_or_default().to_owned(),
        item["start"].as_u64().unwrap_or_default() as usize,
    )
}

fn key(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn context(left: &str, right: &str) -> Context {
    // Store closest characters first on both sides. Stop at markup or line
    // breaks to avoid treating generated text as a literal source anchor.
    let literal = |c: &char| !"\r\n#@$[]<>".contains(*c);
    let alnum = |c: &char| c.is_alphanumeric();
    (
        left.chars()
            .rev()
            .take(64)
            .take_while(literal)
            .filter(alnum)
            .take(8)
            .collect(),
        right
            .chars()
            .take(64)
            .take_while(literal)
            .filter(alnum)
            .take(8)
            .collect(),
    )
}

// Use the longest available context on either side. Ambiguous fragments
// have no destination. No guessing when a PDF has extra links or a TOC.
fn signature((a, b): &Context, n: usize, m: usize) -> Context {
    (a.chars().take(n).collect(), b.chars().take(m).collect())
}

impl Hints {
    pub fn record(&mut self, path: &str, item: &Item, text: &str, figure: bool) {
        let pos = || (path.to_owned(), item.start);
        if item.conditional && matches!(item.kind, "heading" | "label" | "ref") {
            self.dynamic.insert(pos());
        } else if figure {
            self.figures.insert(pos());
        } else if item.kind == "ref" {
            self.references
                .insert(pos(), context(&text[..item.start], &text[item.end..]));
        }
    }

    pub fn apply(
        self,
        data: &Value,
        headings: &mut [Value],
        refs: &mut [Value],
        labels: &mut [Value],
        diagnostics: &mut Vec<Value>,
    ) -> &'static str {
        // Multiple rules can define intentional changes of typeface. Only
        // flag a single unambiguous primary family absent from all PDF fonts.
        if self.fonts.len() == 1
            && let Some(font) = self.fonts.first()
            && let Some(used) = data["fonts"].as_array().filter(|v| !v.is_empty())
            && !diagnostics.iter().any(|d| d["code"] == "VEZ_FONT_FALLBACK")
        {
            let requested = key(font).to_lowercase();
            let present = used.iter().filter_map(Value::as_str).any(|name| {
                let family = name.split_once('+').map_or(name, |(_, suffix)| suffix);
                key(family).to_lowercase().starts_with(&requested)
            });
            if !present && !requested.is_empty() {
                diagnostics.push(json!({"code":"VEZ_FONT_FALLBACK","severity":"warning","origin":"vez-pdf",
                    "font":font,"message":format!("Primary font {font} was not found in the typeset PDF. Check font substitution.")}));
            }
        }
        let mut complete = data["truncated"] != true;
        let mut bookmarks = BTreeMap::new();
        for bookmark in data["bookmarks"].as_array().into_iter().flatten() {
            let title = key(bookmark["title"].as_str().unwrap_or_default());
            bookmarks
                .entry(title)
                .and_modify(|p| *p = None)
                .or_insert(bookmark["page"].as_u64());
        }
        let mut titles = BTreeMap::new();
        for item in headings.iter() {
            *titles
                .entry(key(item["value"].as_str().unwrap_or_default()))
                .or_insert(0usize) += 1;
        }
        for item in headings {
            let title = key(item["value"].as_str().unwrap_or_default());
            let page = bookmarks
                .get(&title)
                .copied()
                .flatten()
                .filter(|_| titles[&title] == 1 && !self.dynamic.contains(&position(item)));
            item["page"] = json!(page);
            complete &= page.is_some();
        }

        let mut label_ids = BTreeMap::new();
        for (i, item) in labels.iter_mut().enumerate() {
            item["page"] = Value::Null;
            let id = item["value"].as_str().unwrap_or_default().to_owned();
            label_ids
                .entry(id)
                .and_modify(|v| *v = None)
                .or_insert((!self.dynamic.contains(&position(item))).then_some(i));
        }
        let mut candidates = BTreeMap::<Context, Option<usize>>::new();
        let mut shapes = BTreeSet::new();
        for (i, item) in refs.iter_mut().enumerate() {
            item["page"] = Value::Null;
            if let Some(anchor) = self.references.get(&position(item)) {
                let shape = (anchor.0.chars().count(), anchor.1.chars().count());
                if shape.0 + shape.1 >= 3 {
                    shapes.insert(shape);
                    candidates
                        .entry(anchor.clone())
                        .and_modify(|v| *v = None)
                        .or_insert(Some(i));
                }
            }
        }
        let mut matches = BTreeMap::<usize, Option<&Value>>::new();
        if data["truncated"] != true {
            for link in data["links"].as_array().into_iter().flatten() {
                let anchor = context(
                    link["before"].as_str().unwrap_or_default(),
                    link["after"].as_str().unwrap_or_default(),
                );
                let mut found = Vec::new();
                for &(a, b) in &shapes {
                    if let Some(Some(i)) = candidates.get(&signature(&anchor, a, b)) {
                        found.push(*i);
                    }
                }
                for &i in &found {
                    matches
                        .entry(i)
                        .and_modify(|v| *v = None)
                        .or_insert((found.len() == 1).then_some(link));
                }
            }
        }
        let mut destinations = BTreeMap::new();
        let mut first = BTreeMap::new();
        for (i, item) in refs.iter_mut().enumerate() {
            let id = item["value"].as_str().unwrap_or_default();
            let Some(&Some(index)) = label_ids.get(id) else {
                complete = false;
                continue;
            };
            let link = matches.get(&i).copied().flatten();
            let page = link.and_then(|v| v["page"].as_u64());
            first.entry(index).or_insert(page);
            let Some(link) = link else {
                complete = false;
                continue;
            };
            item["page"] = json!(page);
            item["bounds"] = link["bounds"].clone();
            let destination = link["target"].as_u64();
            destinations
                .entry(index)
                .and_modify(|value| {
                    if *value != destination {
                        *value = None
                    }
                })
                .or_insert(destination);
        }
        for (index, item) in labels.iter_mut().enumerate() {
            let Some(&Some(page)) = destinations.get(&index) else {
                complete = false;
                continue;
            };
            item["page"] = json!(page);
            if !self.figures.contains(&position(item)) {
                continue;
            }
            item["object"] = json!("figure");
            if let Some(&Some(reference)) = first.get(&index)
                && (page < reference || page >= reference + 3)
            {
                diagnostics.push(json!({"origin":"vez-pdf","severity":"warning","code":"VEZ_FLOAT_DRIFT",
                    "message":format!("Figure or table {} is on page {page}, first referenced on page {reference}",item["value"]),
                    "page":page,"referencePage":reference,"path":item["path"],"line":item["line"],"column":item["column"]}));
            }
        }
        if complete { "checked" } else { "unverifiable" }
    }
}
