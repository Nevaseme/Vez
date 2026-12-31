// SPDX-License-Identifier: GPL-3.0-or-later
//! Historical reports are data, never instructions to open a file or edit a
//! manuscript. The only values copied from them are checked IDs and states.
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn project_name(name: &str) -> bool {
    name.len() <= 4096
        && !name.contains([':', '\\'])
        && !name.chars().any(char::is_control)
        && name.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

fn valid_id(id: &str) -> bool {
    id.len() <= 128
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
}

// Compare the recorded source bytes, never a path on the machine reading
// the report. A missing file or hash cannot prove a correction.
fn evidence_hash<'a>(report: &'a Value, item: &Value) -> Option<&'a str> {
    let path = item["evidence"]["path"]
        .as_str()
        .filter(|s| project_name(s))?;
    let file = report["files"].get(path)?;
    let kind = item["kind"].as_str()?;
    if !matches!(
        (kind, file["kind"].as_str()?),
        ("measurement" | "table", "csv") | ("citation" | "qualitative", "pdf")
    ) {
        return None;
    }
    let hash = file["sha256"].as_str()?;
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hash)
}

fn change(
    previous: &Value,
    current: &Value,
    before: Option<&Value>,
    after: Option<&Value>,
    same_conditions: bool,
) -> &'static str {
    let Some(after) = after else { return "removed" };
    let proof = evidence_hash(current, after);
    if proof.is_none() || after["state"] == "unverifiable" {
        return "recheck";
    }
    let Some(before) = before else { return "new" };
    // The same ID can be redirected to another CSV cell or PDF page in
    // unchanged evidence. Only manuscript offsets may move freely.
    // The first differing cell moves as a whole table is corrected.
    let same_target = if after["kind"] == "table" {
        before["evidence"]["path"] == after["evidence"]["path"]
            && before["headerRows"] == after["headerRows"]
    } else {
        before["evidence"] == after["evidence"] && before["expected"] == after["expected"]
    };
    if !same_conditions
        || before["state"] == "unverifiable"
        || evidence_hash(previous, before) != proof
        || before["kind"] != after["kind"]
        || !same_target
        || before["anchor"] != after["anchor"]
        || before["claimIdentity"] != after["claimIdentity"]
    {
        return "recheck";
    }
    match (
        before["state"] == "candidate",
        after["state"] == "candidate",
    ) {
        (true, false) => "resolved",
        (true, true) => "continuing",
        (false, true) => "new",
        (false, false) => "unchanged",
    }
}

/// One row per ID in stable order, regardless of the order in either report.
/// Revisions may differ: editing a number is precisely what we want to track.
pub fn compare(previous: &Value, current: &Value) -> Result<Value> {
    ensure!(
        previous["main"].as_str().is_some_and(project_name) && previous["main"] == current["main"],
        "Expected two reports for the same manuscript"
    );
    let mut pairs: BTreeMap<&str, [Option<&Value>; 2]> = BTreeMap::new();
    for (index, report) in [previous, current].into_iter().enumerate() {
        ensure!(
            report["schema"] == 1
                && (report["rules"] == super::paper::RULES
                    || report["rules"] == "manuscript/1"
                    || report["rules"] == "manuscript/2"
                    || report["rules"] == "manuscript/3"),
            "Unsupported manuscript report format or rules"
        );
        let findings = report["findings"]
            .as_array()
            .context("Missing evidence findings")?;
        ensure!(findings.len() <= 512, "Too many evidence findings");
        for item in findings {
            let id = item["id"]
                .as_str()
                .filter(|id| valid_id(id))
                .context("Invalid finding ID")?;
            ensure!(
                matches!(
                    item["state"].as_str(),
                    Some("candidate" | "consistent" | "unverifiable")
                ),
                "Invalid finding state"
            );
            let slot = &mut pairs.entry(id).or_default()[index];
            ensure!(slot.replace(item).is_none(), "Duplicate finding ID");
        }
    }
    let same_conditions = previous["rules"] == current["rules"]
        && previous["conditions"].is_object()
        && previous["conditions"] == current["conditions"];
    Ok(Value::Array(
        pairs
            .into_iter()
            .map(|(id, [before, after])| {
                json!({
                    "id": id,
                    "change": change(previous, current, before, after, same_conditions),
                    "before": before.map(|f| &f["state"]),
                    "after": after.map(|f| &f["state"]),
                })
            })
            .collect(),
    ))
}

// Compare multiplicities, not line numbers: inserting a heading must not
// turn every later warning into a correction. Never return a message, path or
// action from an old report. Different rules or conditions prohibit a delta.
pub fn diagnostic_diff(previous: &Value, current: &Value) -> Result<Value> {
    ensure!(
        previous["main"] == current["main"],
        "Expected the same manuscript."
    );
    let mut counts = BTreeMap::<[u8; 32], [usize; 2]>::new();
    let mut totals = [0usize; 2];
    for (i, report) in [previous, current].into_iter().enumerate() {
        let Some(items) = report["diagnostics"].as_array() else {
            return Ok(json!({"comparable":false}));
        };
        ensure!(items.len() <= 50_000, "Too many prior diagnostics.");
        totals[i] = items.len();
        for row in items {
            use sha2::{Digest as _, Sha256};
            let mut hash = Sha256::new();
            for name in [
                "origin", "severity", "code", "path", "page", "message", "value",
            ] {
                let v = &row[name];
                ensure!(
                    v.is_null() || v.is_string() || v.is_number(),
                    "Invalid diagnostic field"
                );
                hash.update(serde_json::to_vec(v)?);
                hash.update([0]);
            }
            counts.entry(hash.finalize().into()).or_default()[i] += 1;
        }
    }
    let [before, after] = totals;
    if previous["rules"] != current["rules"]
        || previous["conditions"] != current["conditions"]
        || previous["coverage"] != current["coverage"]
    {
        return Ok(json!({"comparable":false,"before":before,"after":after}));
    }
    let continuing: usize = counts.values().map(|[a, b]| a.min(b)).sum();
    Ok(
        json!({"comparable":true,"before":before,"after":after,"added":after-continuing,
        "removed":before-continuing,"continuing":continuing}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(items: &[(&str, &str)]) -> Value {
        let findings = items
            .iter()
            .map(|(id, state)| {
                json!({
                    "id": id, "kind": "measurement", "anchor": "result", "state": state,
                    "path": "chapter.typ", "line": 4, "column": 5, "expected": "1.3",
                    "observed": if *state == "candidate" { "3" } else { "1.3" },
                    "evidence": {"path":"data/測定.csv", "row": 4, "csvColumn": 2}
                })
            })
            .collect::<Vec<_>>();
        json!({
            "schema": 1, "rules":"manuscript/1", "main":"main.typ",
            "conditions":{"system":true},
            "files":{"data/測定.csv":{"kind":"csv","sha256":"a".repeat(64)}},
            "findings":findings
        })
    }

    #[test]
    fn diagnostics_count_repetitions_and_do_not_echo_historic_input() -> Result<()> {
        let mut old = report(&[]);
        let mut now = old.clone();
        old["diagnostics"] = json!([{"code":"W","path":"part.typ","line":1},{"code":"W","path":"part.typ","line":4},{"message":"untrusted"}]);
        now["diagnostics"] = json!([{"code":"W","path":"part.typ","line":5},{"code":"X"}]);
        assert_eq!(
            diagnostic_diff(&old, &now)?,
            json!({"comparable":true,"before":3,"after":2,"added":1,"removed":2,"continuing":1})
        );
        now["conditions"]["system"] = json!(false);
        assert_eq!(
            diagnostic_diff(&old, &now)?,
            json!({"comparable":false,"before":3,"after":2})
        );
        Ok(())
    }

    #[test]
    fn tracks_corrections_without_carrying_forward_untrusted_fields() -> Result<()> {
        let mut old = report(&[
            ("gone", "candidate"),
            ("fix", "candidate"),
            ("same", "consistent"),
            ("still", "candidate"),
            ("worse", "consistent"),
        ]);
        old["comparison"] = json!([{"id":"fake","change":"resolved"}]);
        old["findings"][1]["reason"] = json!("spoofed");
        old["findings"][1]["path"] = json!("../../other.typ");
        let mut now = report(&[
            ("still", "candidate"),
            ("same", "consistent"),
            ("fix", "consistent"),
            ("added", "candidate"),
            ("worse", "candidate"),
        ]);
        now["revision"] = json!("edited");
        now["findings"][2]["line"] = json!(100);
        assert_eq!(
            compare(&old, &now)?,
            json!([
                {"id":"added","change":"new","before":null,"after":"candidate"},
                {"id":"fix","change":"resolved","before":"candidate","after":"consistent"},
                {"id":"gone","change":"removed","before":"candidate","after":null},
                {"id":"same","change":"unchanged","before":"consistent","after":"consistent"},
                {"id":"still","change":"continuing","before":"candidate","after":"candidate"},
                {"id":"worse","change":"new","before":"consistent","after":"candidate"}
            ])
        );
        Ok(())
    }

    #[test]
    fn cannot_resolve_against_a_different_or_missing_reference() -> Result<()> {
        let old = report(&[("match", "candidate")]);
        let now = report(&[("match", "consistent")]);
        for (field, value) in [
            ("/conditions/system", json!(false)),
            ("/files/data~1測定.csv/sha256", json!("b".repeat(64))),
            ("/files/data~1測定.csv/kind", json!("missing")),
            ("/findings/0/anchor", json!("elsewhere")),
            ("/findings/0/expected", json!("3")),
            ("/findings/0/kind", json!("citation")),
            ("/findings/0/evidence", Value::Null),
            ("/findings/0/evidence/row", json!(5)),
            ("/findings/0/state", json!("unverifiable")),
        ] {
            let mut changed = old.clone();
            *changed.pointer_mut(field).unwrap() = value;
            assert_eq!(compare(&changed, &now)?[0]["change"], "recheck", "{field}");
            assert_eq!(compare(&now, &changed)?[0]["change"], "recheck", "{field}");
        }
        let mut changed = now.clone();
        changed["files"]["copy.csv"] = now["files"]["data/測定.csv"].clone();
        changed["findings"][0]["evidence"]["path"] = json!("copy.csv");
        assert_eq!(compare(&old, &changed)?[0]["change"], "recheck");
        Ok(())
    }

    #[test]
    fn changing_the_quoted_page_is_not_a_correction() -> Result<()> {
        let mut old = report(&[("cite.1", "candidate")]);
        old["files"] = json!({"paper.pdf":{"kind":"pdf","sha256":"b".repeat(64),"validPdf":true}});
        old["findings"][0]["kind"] = json!("citation");
        old["findings"][0]["evidence"] =
            json!({"path":"paper.pdf", "page":2, "quote":"value 1.3", "cite":"source"});
        let mut now = old.clone();
        now["findings"][0]["observed"] = json!("1.3");
        now["findings"][0]["state"] = json!("consistent");
        assert_eq!(compare(&old, &now)?[0]["change"], "resolved");
        now["findings"][0]["evidence"]["page"] = json!(3);
        assert_eq!(compare(&old, &now)?[0]["change"], "recheck");
        Ok(())
    }

    #[test]
    fn rejects_incompatible_reports_and_ambiguous_ids() {
        let now = report(&[("item-1", "consistent")]);
        for (field, value) in [
            ("/main", json!("other.typ")),
            ("/schema", json!(2)),
            ("/rules", json!("other")),
            ("/findings/0/id", json!("../x")),
            ("/findings/0/id", json!("x".repeat(129))),
            ("/findings/0/state", json!("forged")),
            ("/findings", Value::Null),
        ] {
            let mut old = now.clone();
            *old.pointer_mut(field).unwrap() = value;
            assert!(compare(&old, &now).is_err(), "{field}");
        }
        let duplicate = report(&[("same", "candidate"), ("same", "consistent")]);
        assert!(compare(&duplicate, &now).is_err());
        let mut large = now.clone();
        large["findings"] = json!(vec![Value::Null; 129]);
        assert!(compare(&large, &now).is_err());
    }
}
