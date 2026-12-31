// SPDX-License-Identifier: GPL-3.0-or-later
//! Compare explicitly labelled numbers against a snapshot. A matching PDF
//! digest identifies an edition. It cannot authenticate a quote or its meaning.
use super::{paper_claims, paper_number, paper_table::delimited};
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

// Reports may repeat a single anchor or cell for multiple checks.
const MAX_NUMBER: usize = 1024;

#[path = "paper_cells.rs"]
mod paper_cells;

fn field<'a>(check: &'a Value, key: &str) -> Result<&'a str> {
    check[key]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .with_context(|| format!("Expected nonempty evidence field {key}"))
}

fn index(check: &Value, key: &str) -> Result<u64> {
    check[key]
        .as_u64()
        .filter(|v| *v > 0)
        .with_context(|| format!("Expected positive evidence index {key}"))
}

// Exact decimal comparison without converting potentially long inputs to f64.
fn decimal(text: &str) -> Option<(bool, &str, &str)> {
    if text.len() > MAX_NUMBER {
        return None;
    }
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    let (whole, part) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty()
        || unsigned.ends_with('.')
        || !whole
            .bytes()
            .chain(part.bytes())
            .all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let whole = whole.trim_start_matches('0');
    let part = part.trim_end_matches('0');
    Some((
        text.starts_with('-') && !(whole.is_empty() && part.is_empty()),
        whole,
        part,
    ))
}

fn contains_number(quote: &str, number: &str) -> bool {
    quote.match_indices(number).any(|(i, _)| {
        let mut before = quote[..i].chars().rev();
        let mut after = quote[i + number.len()..].chars();
        let left = before.next();
        let right = after.next();
        !left.is_some_and(|c| {
            c.is_numeric()
                || "+-−.eE".contains(c)
                || (c == ',' && before.next().is_some_and(char::is_numeric))
        }) && !right.is_some_and(|c| {
            c.is_numeric()
                || "eE".contains(c)
                || (".,".contains(c) && after.next().is_some_and(char::is_numeric))
        })
    })
}

// The scanner already excluded comments, raw text and non-markup labels.
// Accept only an adjacent #box[decimal] on the same physical line.
fn observed<'a>(text: &'a str, label: &Value) -> Option<(&'a str, u64)> {
    let start = usize::try_from(label["start"].as_u64()?).ok()?;
    let prefix = text.get(..start)?;
    let boxed = prefix
        .trim_end_matches([' ', '\t'])
        .strip_suffix(']')?
        .trim_end_matches([' ', '\t']);
    let before_value = boxed.trim_end_matches(|c: char| c.is_ascii_digit() || "+-.".contains(c));
    let before = before_value
        .trim_end_matches([' ', '\t'])
        .strip_suffix("#box[")?;
    if before.bytes().rev().take_while(|c| *c == b'\\').count() % 2 != 0 {
        return None;
    }
    let value = &boxed[before_value.len()..];
    decimal(value)?;
    let column = label["column"]
        .as_u64()?
        .checked_sub((prefix.len() - before_value.len()) as u64)?;
    Some((value, column))
}

struct Cell {
    value: Option<String>,
    line: usize,
    column: usize,
}
type Cells = BTreeMap<(u64, u64), Cell>;

// Parse once per CSV, retaining only requested cells. Advance through the raw
// spelling alongside the decoded fields for physical edit positions, including
// embedded newlines, doubled quotes, CRLF and non-ASCII characters.
fn read_cells(text: &str, path: &str, checks: &[Value]) -> Option<Cells> {
    if text.len() > 1024 * 1024 {
        return None;
    }
    let requested: BTreeSet<_> = checks
        .iter()
        .filter(|c| c["csv"] == path)
        .filter_map(|c| Some((c["row"].as_u64()?, c["column"].as_u64()?)))
        .collect();
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut chars = normalized
        .split('\n')
        .enumerate()
        .flat_map(|(line, s)| {
            // Provide a position for an empty final cell at end of file.
            s.chars()
                .chain(std::iter::once('\n'))
                .enumerate()
                .map(move |(col, c)| (line + 1, col + 1, c))
        })
        .peekable();
    let mut cells = Cells::new();
    delimited(&normalized, ',', |r, c, value| {
        let quoted = chars.next_if(|p| p.2 == '"').is_some();
        let key = (r as u64 + 1, c as u64 + 1);
        let mut position = chars.peek().copied();
        for ch in value.chars() {
            let current = chars.next();
            if position.is_some_and(|p| p.2.is_whitespace()) {
                position = current;
            }
            if quoted && ch == '"' {
                chars.next();
            }
        }
        if quoted {
            chars.next();
        }
        chars.next(); // Separator or record terminator.
        if requested.contains(&key)
            && let Some((line, column, _)) = position
        {
            cells.insert(
                key,
                Cell {
                    value: paper_number::quantity(value.trim()).map(|_| value.trim().to_owned()),
                    line,
                    column,
                },
            );
        }
    })?;
    Some(cells)
}

pub fn evaluate(
    checks: &[Value],
    sources: &BTreeMap<String, String>,
    files: &BTreeMap<String, Value>,
    labels: &[Value],
    citations: &[Value],
) -> Result<Vec<Value>> {
    ensure!(checks.len() <= 512, "Too many evidence checks");
    let mut indexes = BTreeMap::new();
    let mut scan_budget = 512usize << 20;
    let mut ids = BTreeSet::new();
    let mut cache = BTreeMap::new();
    let mut results = Vec::with_capacity(checks.len());
    for check in checks {
        let id = field(check, "id")?;
        ensure!(
            id.len() <= 128
                && id.as_bytes()[0].is_ascii_alphanumeric()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
                && ids.insert(id),
            "Invalid or duplicate evidence id"
        );
        if check.get("table").is_some() {
            results.push(paper_cells::evaluate(
                check,
                sources,
                files,
                labels,
                &mut scan_budget,
            )?);
            continue;
        }
        let anchor = check
            .get("anchor")
            .map(|_| field(check, "anchor"))
            .transpose()?;
        let csv = check.get("csv").is_some();
        ensure!(
            csv != check.get("pdf").is_some(),
            "Expected exactly one evidence target"
        );
        let path = field(check, if csv { "csv" } else { "pdf" })?;
        let qualitative = check["kind"] == "qualitative";
        let selected = check
            .get("observed")
            .map(|_| field(check, "observed"))
            .transpose()?;
        ensure!(
            !qualitative
                || (!csv && anchor.is_none() && check.get("value").is_none() && selected.is_none()),
            "Qualitative checks require a literal claim and a PDF without numeric fields"
        );
        ensure!(
            selected.is_none()
                || (anchor.is_none() && selected.and_then(paper_number::quantity).is_some()),
            "Expected a numeric observed field for a literal claim"
        );
        let mut issue = None;
        let mut claim = None;
        if anchor.is_none() {
            let (file, excerpt) = paper_claims::validate(check)?;
            if let Some(text) = sources.get(file) {
                scan_budget = scan_budget
                    .checked_sub(text.len())
                    .context("Literal claim searches exceed 512 MiB.")?;
                if !indexes.contains_key(file) {
                    indexes.insert(file, paper_claims::Index::new(text)?);
                }
                match indexes[file].locate(text, file, excerpt, selected, qualitative) {
                    Ok(found) => claim = Some(found),
                    Err(reason) => issue = Some(reason),
                }
            } else {
                issue = Some("claim_file_missing")
            }
        }
        let label = if let Some(anchor) = anchor {
            let mut matches = labels.iter().filter(|l| l["value"] == anchor);
            match (matches.next(), matches.next()) {
                (Some(one), None) => one,
                (a, _) => {
                    issue = Some(if a.is_some() {
                        "anchor_ambiguous"
                    } else {
                        "anchor_missing"
                    });
                    &Value::Null
                }
            }
        } else {
            claim.as_ref().map_or(&Value::Null, |v| &v.label)
        };
        let number = if let Some(v) = &claim {
            v.observed
                .map(|observed| (observed, v.label["column"].as_u64().unwrap()))
        } else {
            label["path"]
                .as_str()
                .and_then(|p| sources.get(p))
                .and_then(|text| observed(text, label))
        };
        if number.is_none() && !qualitative {
            issue.get_or_insert("anchor_not_numeric");
        }
        let mut evidence = json!({"path":path});
        let file = files.get(path).unwrap_or(&Value::Null);
        let mut expected = None;
        let evidence_issue = if csv {
            let key = (index(check, "row")?, index(check, "column")?);
            evidence["row"] = json!(key.0);
            evidence["csvColumn"] = json!(key.1);
            if file["kind"] != "csv" {
                Some("csv_missing")
            } else {
                let cells = cache
                    .entry(path)
                    .or_insert_with(|| read_cells(sources.get(path)?, path, checks));
                match cells {
                    None => Some("csv_invalid"),
                    Some(cells) => match cells.get(&key) {
                        None => Some("csv_cell_missing"),
                        Some(cell) => {
                            evidence["line"] = json!(cell.line);
                            evidence["column"] = json!(cell.column);
                            expected = cell
                                .value
                                .as_deref()
                                .filter(|v| anchor.is_none() || decimal(v).is_some());
                            expected.is_none().then_some("csv_not_numeric")
                        }
                    },
                }
            }
        } else {
            let cite = field(check, "cite")?;
            let quote = field(check, "quote")?;
            let value = if qualitative {
                ""
            } else {
                field(check, "value")?
            };
            ensure!(
                qualitative
                    || if anchor.is_some() {
                        decimal(value).is_some()
                    } else {
                        paper_number::quantity(value).is_some()
                    },
                "Expected a decimal string for {id}"
            );
            ensure!(
                quote.len() <= 4096 && !quote.contains('\0'),
                "Invalid or oversized quote for {id}."
            );
            expected = (!qualitative).then_some(value);
            evidence["page"] = json!(index(check, "page")?);
            evidence["quote"] = json!(quote);
            evidence["cite"] = json!(cite);
            let hash = check["sha256"].as_str().unwrap_or_default();
            if file["kind"] != "pdf" {
                Some("pdf_missing")
            } else if file["validPdf"] != true {
                Some("pdf_invalid")
            } else if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
                Some("pdf_unconfirmed")
            } else if !file["sha256"]
                .as_str()
                .is_some_and(|h| h.eq_ignore_ascii_case(hash))
            {
                Some("pdf_changed")
            } else if !citations.iter().any(|c| {
                c["path"] == label["path"]
                    && c["value"] == cite
                    && claim.as_ref().map_or_else(
                        || c["line"] == label["line"],
                        |v| {
                            c["conditional"] != true
                                && c["start"]
                                    .as_u64()
                                    .is_some_and(|at| v.paragraph.contains(&(at as usize)))
                        },
                    )
            }) {
                Some("citation_missing")
            } else if !qualitative
                && !(if anchor.is_some() {
                    contains_number(quote, value)
                } else {
                    paper_number::includes(quote, value)
                })
            {
                Some("quote_value_missing")
            } else {
                None
            }
        };
        let (state, reason) = if let Some(reason) = issue.or(evidence_issue) {
            ("unverifiable", reason)
        } else if qualitative {
            ("consistent", "quote_found")
        } else if number.and_then(|v| paper_number::quantity(v.0))
            != expected.and_then(paper_number::quantity)
        {
            ("candidate", "value_mismatch")
        } else {
            (
                "consistent",
                if csv {
                    "csv_value_match"
                } else {
                    "quote_value_match"
                },
            )
        };
        results.push(json!({
            "id":id, "anchor":anchor,"claimIdentity":claim.as_ref().map(|v|&v.identity), "kind":if csv {"measurement"} else if qualitative {"qualitative"} else {"citation"},
            "state":state, "reason":reason, "observed":number.map(|n|n.0), "expected":expected,
            "path":label["path"], "line":label["line"],
            "column":number.map(|n| n.1).or_else(|| label["column"].as_u64()), "evidence":evidence
        }));
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn citation() -> Value {
        json!({"id":"a:1","anchor":"rate","cite":"a/b","pdf":"original.pdf",
            "page":1,"quote":"Control 1.3 times.","value":"1.3","sha256":"a".repeat(64)})
    }

    fn sample(check: Value, content: &str, cited_line: u64, pdf: Value) -> Value {
        let text = format!("= 見出し\r\n🧪 値 #box[{content}] <rate> #cite(label(\"a/b\"))");
        let start = text.find("<rate>").unwrap();
        let column = text[..start].rsplit('\n').next().unwrap().chars().count() + 1;
        let labels =
            [json!({"path":"実験.typ","line":2,"column":column,"start":start,"value":"rate"})];
        let cites = [json!({"path":"実験.typ","line":cited_line,"value":"a/b"})];
        let sources = BTreeMap::from([
            ("実験.typ".into(), text),
            (
                "data.csv".into(),
                "name,number\r\n\"a,\"\"b\r\n観測\", 9007199254740993\r\n".into(),
            ),
        ]);
        let files = BTreeMap::from([
            ("original.pdf".into(), pdf),
            ("data.csv".into(), json!({"kind":"csv"})),
        ]);
        evaluate(&[check], &sources, &files, &labels, &cites)
            .unwrap()
            .remove(0)
    }

    fn pdf() -> Value {
        json!({"kind":"pdf","validPdf":true,"sha256":"a".repeat(64)})
    }

    #[test]
    fn quote_and_locations_are_explicit() {
        let result = sample(citation(), "3", 2, pdf());
        assert_eq!(result["state"], "candidate");
        assert_eq!(result["observed"], "3");
        assert_eq!(result["expected"], "1.3");
        assert_eq!(result["line"], 2);
        assert_eq!(result["column"], 10);
        assert_eq!(result["evidence"]["page"], 1);
        assert_eq!(result["evidence"]["path"], "original.pdf");
        assert_eq!(
            sample(citation(), " 01.30 ", 2, pdf())["reason"],
            "quote_value_match"
        );
        assert_eq!(
            sample(citation(), "1.3", 3, pdf())["reason"],
            "citation_missing"
        );
        for value in ["1.3 ± 2", "13e-1", "#n", "NaN", "", "1.\n3"] {
            assert_eq!(
                sample(citation(), value, 2, pdf())["reason"],
                "anchor_not_numeric"
            );
        }
    }

    #[test]
    fn do_not_infer_support_from_partial_or_stale_evidence() {
        for text in ["11.3", "-1.3", "1.30", "1.3e2", "1.3,000", "1,001.3"] {
            assert!(!contains_number(text, "1.3"));
        }
        let mut check = citation();
        check["quote"] = json!("11.3 times");
        assert_eq!(
            sample(check.clone(), "1.3", 2, pdf())["reason"],
            "quote_value_missing"
        );
        check["sha256"] = json!("b".repeat(64));
        assert_eq!(
            sample(check.clone(), "3", 2, pdf())["reason"],
            "pdf_changed"
        );
        check["sha256"] = Value::Null;
        assert_eq!(
            sample(check.clone(), "3", 2, pdf())["reason"],
            "pdf_unconfirmed"
        );
        assert_eq!(
            sample(check.clone(), "3", 2, Value::Null)["reason"],
            "pdf_missing"
        );
        assert_eq!(
            sample(check, "3", 2, json!({"kind":"pdf","validPdf":false}))["reason"],
            "pdf_invalid"
        );
    }

    #[test]
    fn quoted_csv_has_real_navigation_positions_and_exact_numbers() {
        let mut check = json!({"id":"count","anchor":"rate","csv":"data.csv","row":2,"column":2});
        let result = sample(check.clone(), "9007199254740992", 0, Value::Null);
        assert_eq!(result["state"], "candidate");
        assert_eq!(result["expected"], "9007199254740993");
        assert_eq!(result["evidence"]["line"], 3);
        assert_eq!(result["evidence"]["column"], 6);
        assert_eq!(
            sample(check.clone(), "9007199254740993", 0, Value::Null)["state"],
            "consistent"
        );
        check["column"] = json!(1);
        assert_eq!(
            sample(check.clone(), "1", 0, Value::Null)["reason"],
            "csv_not_numeric"
        );
        check["column"] = json!(3);
        assert_eq!(
            sample(check, "1", 0, Value::Null)["reason"],
            "csv_cell_missing"
        );
    }

    #[test]
    fn refuse_non_adjacent_values_and_unbounded_payloads() {
        for source in [r"\#box[1] ", "#box[1]text ", "#box[1] [2] ", "#box[1]\n"] {
            let label = json!({"start":source.len(),"column":source.len()+1});
            assert!(observed(source, &label).is_none());
        }
        assert!(decimal(&"1".repeat(MAX_NUMBER + 1)).is_none());
        let checks = [json!({"csv":"x.csv","row":1,"column":2})];
        let cells = read_cells("測定,", "x.csv", &checks).unwrap();
        assert!(cells[&(1, 2)].value.is_none());
        assert_eq!(cells[&(1, 2)].column, 4);
        assert!(read_cells("a,b\r\nc", "x.csv", &checks).is_none());
    }

    #[test]
    fn reject_duplicate_ids_and_ambiguous_anchors() {
        let run = |checks: &[Value], labels: &[Value]| {
            evaluate(checks, &BTreeMap::new(), &BTreeMap::new(), labels, &[])
        };
        assert!(run(&[citation(), citation()], &[]).is_err());
        let l = json!({"value":"rate"});
        let rows = run(&[citation()], &[l.clone(), l]).unwrap();
        assert_eq!(rows[0]["reason"], "anchor_ambiguous");
        assert!(rows[0]["path"].is_null());
        assert_eq!(
            run(&[citation()], &[]).unwrap()[0]["reason"],
            "anchor_missing"
        );
    }
}
