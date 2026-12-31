// SPDX-License-Identifier: GPL-3.0-or-later
//! Extract Hayagriva fields without flattening duplicate top-level keys.
//! One record is live at a time. Never follow YAML tags, anchors or aliases.
use super::{MAX_ENTRIES, Record, clean, year};
use anyhow::{Context as _, Result, bail, ensure};
use serde_json::{Map, Value};
use std::str::Chars;
use yaml_rust2::parser::{Event as E, Parser};

fn read(p: &mut Parser<Chars<'_>>, depth: usize, left: &mut usize) -> Result<Value> {
    ensure!(
        depth <= 24 && *left > 0,
        "Bibliography nesting or size limit exceeded."
    );
    *left -= 1;
    Ok(match p.next_token()?.0 {
        E::Scalar(value, _, 0, None) => Value::String(value),
        E::SequenceStart(0, None) => {
            let mut out = Vec::new();
            while !matches!(p.peek()?.0, E::SequenceEnd) {
                out.push(read(p, depth + 1, left)?);
            }
            p.next_token()?;
            Value::Array(out)
        }
        E::MappingStart(0, None) => {
            let mut out = Map::new();
            while !matches!(p.peek()?.0, E::MappingEnd) {
                let E::Scalar(key, _, 0, None) = p.next_token()?.0 else {
                    bail!("Expected a plain field name.")
                };
                ensure!(
                    out.insert(key, read(p, depth + 1, left)?).is_none(),
                    "Duplicate Hayagriva field."
                );
            }
            p.next_token()?;
            Value::Object(out)
        }
        _ => bail!("Unsupported YAML tag, anchor, alias or complex mapping."),
    })
}

fn first(value: &Value) -> &Value {
    value.as_array().and_then(|a| a.first()).unwrap_or(value)
}
fn text(value: &Value) -> String {
    let value = first(value);
    value
        .as_str()
        .or_else(|| value["value"].as_str())
        .or_else(|| value["url"].as_str())
        .map(clean)
        .filter(|s| s != "~")
        .unwrap_or_default()
}
fn author(v: &Value) -> String {
    if !v.is_object() {
        return text(v);
    }
    let family = text(&v["name"]);
    let given = text(&v["given-name"]);
    if given.is_empty() {
        family
    } else {
        format!("{family}, {given}")
    }
}
fn record(key: String, start: usize, value: &Value) -> Record {
    let parent = first(&value["parent"]);
    let get = |name: &str| {
        if value[name].is_null() {
            text(&parent[name])
        } else {
            text(&value[name])
        }
    };
    let people = if value["author"].is_null() {
        &value["editor"]
    } else {
        &value["author"]
    };
    let authors = people
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(std::slice::from_ref(people))
        .iter()
        .map(author)
        .filter(|s| !s.is_empty())
        .collect();
    let serial = |name: &str| {
        if value["serial-number"][name].is_null() {
            text(&value[name])
        } else {
            text(&value["serial-number"][name])
        }
    };
    Record {
        key,
        start,
        kind: text(&value["type"]).to_ascii_lowercase(),
        title: text(&value["title"]),
        authors,
        year: year(&get("date")),
        venue: text(&parent["title"]),
        volume: get("volume"),
        issue: get("issue"),
        pages: text(&value["page-range"]),
        doi: serial("doi"),
        pmid: serial("pmid"),
        arxiv: serial("arxiv"),
        url: text(&value["url"]),
        ..Record::default()
    }
}
pub(super) fn parse(input: &str) -> Result<Vec<Record>> {
    let mut p = Parser::new_from_str(input);
    ensure!(
        matches!(p.next_token()?.0, E::StreamStart)
            && matches!(p.next_token()?.0, E::DocumentStart)
            && matches!(p.next_token()?.0, E::MappingStart(0, None)),
        "Expected a bibliography mapping."
    );
    let mut rows = Vec::<Record>::new();
    let mut positions = input.char_indices().enumerate().peekable();
    let mut left = 500_000;
    while !matches!(p.peek()?.0, E::MappingEnd) {
        let (E::Scalar(key, _, 0, None), marker) = p.next_token()? else {
            bail!("Invalid reference key.")
        };
        ensure!(rows.len() < MAX_ENTRIES, "Too many bibliography entries.");
        while positions.peek().is_some_and(|(i, _)| *i < marker.index()) {
            positions.next();
        }
        let start = positions.peek().context("Invalid YAML position.")?.1.0;
        if let Some(previous) = rows.last_mut() {
            previous.end = previous.start
                + input[previous.start..start]
                    .trim_end_matches(|c: char| c.is_whitespace() || c == ',')
                    .len();
        }
        let value = read(&mut p, 0, &mut left)?;
        ensure!(value.is_object(), "Expected a bibliography entry.");
        rows.push(record(key, start, &value));
    }
    if let Some(last) = rows.last_mut() {
        last.end = input.trim_end().len();
    }
    p.next_token()?;
    ensure!(
        matches!(p.next_token()?.0, E::DocumentEnd) && matches!(p.next_token()?.0, E::StreamEnd),
        "Only one bibliography document is supported."
    );
    Ok(rows)
}
