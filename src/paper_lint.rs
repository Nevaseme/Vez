// SPDX-License-Identifier: GPL-3.0-or-later
//! Inexpensive manuscript checks on the same Typst syntax tree as the
//! dependency scan. No regular expressions over arbitrary code or raw text.
use super::paper_scan::Item;
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use typst_syntax::{LinkedNode, SyntaxKind as K, ast};

const RULES: [&str; 6] = [
    "draft",
    "captions",
    "hardcoded-refs",
    "units",
    "unused-labels",
    "duplicate-labels",
];
const DRAFT: u8 = 1;
const CAPTIONS: u8 = 2;
const HARDCODED: u8 = 4;
const UNITS: u8 = 8;
const UNUSED: u8 = 16;
const DUPLICATE: u8 = 32;
const DEFAULT: u8 = DRAFT | CAPTIONS | HARDCODED | UNITS | UNUSED;

#[derive(Default, Copy, Clone)]
pub struct Checks(u8);
impl Checks {
    pub fn parse(input: &Value) -> Result<Self> {
        if input.is_null() {
            return Ok(Self(DEFAULT));
        }
        let mut flags = 0;
        let mut add = |key: &str| -> Result<()> {
            let bit = if key == "default" {
                DEFAULT
            } else {
                let i = RULES
                    .iter()
                    .position(|&name| name == key)
                    .context("Unknown manuscript check.")?;
                1 << i
            };
            ensure!(flags & bit == 0, "Repeated manuscript check.");
            flags |= bit;
            Ok(())
        };
        if let Some(text) = input.as_str() {
            for name in text.split(',') {
                add(name.trim())?;
            }
        } else {
            for item in input.as_array().context("Invalid checks.")? {
                add(item.as_str().context("Invalid check name.")?)?;
            }
        }
        ensure!(flags > 0, "Select at least one check.");
        Ok(Self(flags))
    }
    pub fn names(self) -> Value {
        json!(
            RULES
                .iter()
                .enumerate()
                .filter_map(|(i, &name)| (self.0 & (1 << i) != 0).then_some(name))
                .collect::<Vec<_>>()
        )
    }
    pub fn active(self) -> bool {
        self.0 != 0
    }

    pub fn visit(self, text: &str, node: &LinkedNode<'_>, out: &mut Vec<Item>) {
        let start = node.offset();
        let end = node.range().end;
        let mut emit = |kind: &'static str, a: usize, b: usize, value: String| {
            if out.len() < 50_001 {
                out.push(Item {
                    kind,
                    start: a,
                    end: b,
                    value,
                    level: 0,
                    conditional: false,
                });
            }
        };
        match node.kind() {
            K::LineComment | K::BlockComment | K::Text => {
                let part = &text[start..end];
                if self.0 & DRAFT != 0 {
                    for (i, word) in part
                        .match_indices("TODO")
                        .chain(part.match_indices("FIXME"))
                    {
                        if !part[..i].ends_with(char::is_alphanumeric)
                            && !part[i + word.len()..].starts_with(char::is_alphanumeric)
                        {
                            emit(
                                "VEZ_DRAFT_MARKER",
                                start + i,
                                start + i + word.len(),
                                format!("Review the remaining {word} marker."),
                            );
                        }
                    }
                }
                if node.kind() != K::Text {
                    return;
                }
                if self.0 & HARDCODED != 0 {
                    for (i, c) in part.char_indices() {
                        if !matches!(c, '図' | '表' | '式' | 'F' | 'f' | 'T' | 't' | 'E' | 'e') {
                            continue;
                        }
                        let pos = start + i;
                        if let Some(token) = hardcoded(text, pos) {
                            emit(
                                "VEZ_HARDCODED_REF",
                                pos,
                                pos + token.len(),
                                format!("Check the hard-coded reference '{token}'."),
                            );
                        }
                    }
                }
                if self.0 & UNITS != 0 {
                    for (i, c) in part.char_indices().filter(|(_, c)| c.is_ascii_digit()) {
                        let pos = start + i + c.len_utf8();
                        if let Some((unit, width)) = unit_after(&text[pos..]) {
                            emit(
                                "unit",
                                pos + width,
                                pos + width + unit.len(),
                                if width > 0 {
                                    format!(" {unit}")
                                } else {
                                    unit.into()
                                },
                            );
                        }
                    }
                }
            }
            K::FuncCall | K::Equation => {
                let name = node
                    .cast::<ast::FuncCall>()
                    .map(super::paper_scan::callee)
                    .unwrap_or("");
                if self.0 & DRAFT != 0 && matches!(name, "todo" | "highlight") {
                    emit(
                        "VEZ_DRAFT_MARKER",
                        start,
                        end,
                        format!("Review #{name} before submission."),
                    );
                }
                if self.0 & CAPTIONS != 0
                    && name == "figure"
                    && node
                        .children()
                        .find(|c| c.kind() == K::Args)
                        .is_some_and(|args| {
                            !args.children().any(|a| {
                                a.kind() == K::Spread
                                    || (a.kind() == K::Named
                                        && a.children()
                                            .next()
                                            .is_some_and(|key| key.leaf_text() == "caption"))
                            })
                        })
                {
                    emit(
                        "VEZ_FIGURE_NO_CAPTION",
                        start,
                        end,
                        "Figure or table has no caption.".into(),
                    );
                }
                let display = node.kind() == K::Equation && text[start..end].starts_with("$ ");
                if self.0 & UNUSED != 0
                    && (name == "figure" || display)
                    && let Some(label) = node
                        .next_sibling()
                        .and_then(|n| n.cast::<ast::Label>().map(|v| v.get().to_owned()))
                {
                    emit("object-label", start, end, label);
                }
            }
            _ => {}
        }
    }
}

fn hardcoded(text: &str, at: usize) -> Option<&str> {
    let s = &text[at..];
    if text[..at]
        .ends_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '#' | '@' | '_' | '-'))
    {
        return None;
    }
    let name = ["図", "表", "式", "Figure", "Table", "Eq.", "Equation"]
        .into_iter()
        .find(|name| {
            s.get(..name.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(name))
        })?;
    let rest = s[name.len()..].trim_start_matches([' ', '\t', '\u{a0}', '~']);
    let paren = rest.starts_with(['(', '（']);
    let digits = if paren {
        &rest[rest.chars().next()?.len_utf8()..]
    } else {
        rest
    };
    let n = digits
        .bytes()
        .take(6)
        .take_while(u8::is_ascii_digit)
        .count();
    if n == 0 || n >= 6 {
        return None;
    }
    let tail = &digits[n..];
    let close = if paren {
        tail.chars()
            .next()
            .filter(|c| matches!(c, ')' | '）'))?
            .len_utf8()
    } else {
        0
    };
    if tail[close..].starts_with(|c: char| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(&s[..s.len() - tail.len() + close])
}

/// The existing reference inspector and CLI agree on the supported units.
pub fn unit_after(tail: &str) -> Option<(&str, usize)> {
    let after = tail.trim_start_matches([' ', '\u{a0}', '\u{202f}', '\u{2009}', '~']);
    let unit = after
        .split(|c: char| {
            !c.is_ascii_alphabetic() && !matches!(c, '°' | '℃' | 'μ' | 'µ' | '%' | 'Ω')
        })
        .next()?;
    matches!(
        unit,
        "mm" | "cm"
            | "km"
            | "mg"
            | "kg"
            | "mol"
            | "mmol"
            | "mL"
            | "ml"
            | "kPa"
            | "Pa"
            | "MPa"
            | "Hz"
            | "MHz"
            | "kHz"
            | "kW"
            | "mW"
            | "mV"
            | "mA"
            | "ms"
            | "ns"
            | "nm"
            | "μm"
            | "µm"
            | "μg"
            | "µg"
            | "μL"
            | "µL"
            | "°C"
            | "℃"
            | "%"
            | "rpm"
            | "Ω"
    )
    .then_some((unit, tail.len() - after.len()))
}

#[derive(Default)]
pub struct State {
    pub checks: Checks,
    objects: BTreeSet<String>,
    units: BTreeMap<String, String>,
}
impl State {
    pub fn record(&mut self, mut row: Value, diagnostics: &mut Vec<Value>) {
        let kind = row["kind"].as_str().unwrap_or("");
        let value = row["value"].as_str().unwrap_or("");
        let (code, message) = match kind {
            "object-label" => {
                self.objects.insert(value.to_owned());
                return;
            }
            "unit" => {
                let key = value.trim().replace('µ', "μ").replace('℃', "°C");
                let first = self
                    .units
                    .entry(key.clone())
                    .or_insert_with(|| value.to_owned());
                if first == value {
                    return;
                }
                (
                    "VEZ_UNIT_CONSISTENCY",
                    format!(
                        "Inconsistent spacing or symbol for {key}. First occurrence uses '1{first}'."
                    ),
                )
            }
            _ => (kind, value.to_owned()),
        };
        row["code"] = json!(code);
        row["origin"] = json!("vez");
        row["severity"] = json!("warning");
        row["message"] = json!(message);
        row["kind"] = json!("lint");
        row.as_object_mut().unwrap().remove("value");
        diagnostics.push(row);
    }

    pub fn labels(
        &self,
        labels: &[Value],
        references: &[Value],
        findings: &[Value],
        uncertain: bool,
        out: &mut Vec<Value>,
    ) {
        let used: BTreeSet<_> = references
            .iter()
            .filter_map(|r| r["value"].as_str())
            .chain(findings.iter().filter_map(|e| e["anchor"].as_str()))
            .collect();
        let mut seen = BTreeMap::new();
        for label in labels {
            let Some(key) = label["value"].as_str() else {
                continue;
            };
            let referenced = used.contains(key);
            let mut row = label.clone();
            if let Some(first) = seen.get(key) {
                if !referenced && self.checks.0 & DUPLICATE == 0 {
                    continue;
                }
                row["code"] = json!("VEZ_LABEL_DUPLICATE");
                row["message"] = json!(format!("Duplicate label <{key}>."));
                row["related"] = json!(first);
            } else {
                seen.insert(key, label);
                if referenced || uncertain || !self.objects.contains(key) {
                    continue;
                }
                row["code"] = json!("VEZ_LABEL_UNUSED");
                row["message"] = json!(format!("No static reference to <{key}>."));
            }
            row["origin"] = json!("vez");
            row["severity"] = json!("warning");
            out.push(row);
        }
    }
}
