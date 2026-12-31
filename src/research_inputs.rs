// SPDX-License-Identifier: GPL-3.0-or-later
//! Optional, editable Typst line comments. Reading a block never executes a worker.
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

const HEADER: &str = "// vez-research-v1 ";
const ROW: &str = "//|";
const RESULT: &str = "// vez-result";
const END: &str = "// vez-end";
const FIELDS: &[&str] = &[
    "mode",
    "x",
    "y",
    "sigma",
    "xlabel",
    "ylabel",
    "sheet",
    "option",
    "dataSha256",
];
const INVALID: &str =
    "Select one complete research block. / 研究ツールのブロック全体を1つ選択してください。";
const MAX_DATA: usize = 64 * 1024;

// Reject line separators recognized by Typst, even those Rust's lines() doesn't split.
fn safe_line(s: &str) -> bool {
    !s.contains([
        '\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}', '\0',
    ])
}

fn settings(input: &Value) -> Result<Value> {
    let mut opts = json!({});
    for &key in FIELDS {
        let value = input[key].as_str().unwrap_or("");
        ensure!(safe_line(value) && value.len() <= 512, "{INVALID}");
        if !value.is_empty() {
            opts[key] = json!(value);
        }
    }
    ensure!(opts["mode"].is_string(), "{INVALID}");
    ensure!(
        opts["dataSha256"]
            .as_str()
            .is_none_or(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())),
        "{INVALID}"
    );
    Ok(opts)
}

pub fn validate(inputs: &Value) -> Result<&str> {
    let data = inputs["data"].as_str().context(INVALID)?;
    ensure!(
        inputs["file"].as_str().unwrap_or("").is_empty()
            && data.len() <= MAX_DATA
            && data.lines().take(4097).count() <= 4096,
        "Use text up to 64 KiB and 4096 lines. / 入力の保存は64 KiB・4096行までのテキストが対象です。"
    );
    ensure!(
        !data.trim().is_empty() && data.lines().all(safe_line),
        "{INVALID}"
    );
    if inputs["mode"] == "rdkit" {
        ensure!(
            data.len() <= 256
                && safe_line(data)
                && matches!(inputs["option"].as_str(), Some("color" | "mono")),
            "{INVALID}"
        );
    }
    Ok(data)
}

fn data_hash<'a>(rows: impl Iterator<Item = &'a str>) -> String {
    let mut hash = Sha256::new();
    for (i, row) in rows.enumerate() {
        if i > 0 {
            hash.update(b"\n");
        }
        hash.update(row.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

/// Only inspect the inline rows. No worker, stored path or generated code
/// participates. Legacy blocks without a recorded hash remain editable.
pub fn stale(text: &str) -> bool {
    let Some(rest) = text.strip_prefix(HEADER) else {
        return false;
    };
    let mut lines = rest.lines();
    let Some(header) = lines.next().filter(|s| s.len() <= 32 * 1024) else {
        return false;
    };
    let Ok(raw) = serde_json::from_str::<Value>(header) else {
        return false;
    };
    let Some(expected) = raw["dataSha256"].as_str() else {
        return false;
    };
    let mut rows = Vec::new();
    let mut bytes = 0;
    for line in lines.take(4097) {
        if line == RESULT {
            return !data_hash(rows.into_iter()).eq_ignore_ascii_case(expected);
        }
        let Some(row) = line.strip_prefix(ROW) else {
            return true;
        };
        bytes += row.len();
        if bytes > MAX_DATA {
            return true;
        }
        rows.push(row);
    }
    true
}

pub fn wrap(inputs: &Value, output: &str, newline: bool) -> Result<String> {
    let data = validate(inputs)?;
    let mut config = settings(inputs)?;
    config["dataSha256"] = json!(data_hash(data.lines()));
    let mut block = format!("{HEADER}{config}\n");
    for line in data.lines() {
        block.push_str(ROW);
        block.push_str(line);
        block.push('\n');
    }
    block.push_str(RESULT);
    block.push('\n');
    block.push_str(output.trim_end());
    block.push('\n');
    block.push_str(END);
    if newline {
        block.push('\n');
    }
    Ok(block)
}

// Probe only through the marker so opening the catalog for a large
// ordinary selection never materializes that selection.
pub fn starts_block(chars: impl Iterator<Item = char>) -> bool {
    let mut input = chars.skip_while(|c| c.is_whitespace());
    HEADER.chars().all(|c| input.next() == Some(c))
}

pub fn read(selected: &str) -> Result<Option<Value>> {
    let Some(rest) = selected.trim().strip_prefix(HEADER) else {
        return Ok(None);
    };
    let (header, rest) = rest.split_once('\n').context(INVALID)?;
    ensure!(header.len() <= 32 * 1024, "{INVALID}");
    let raw: Value = serde_json::from_str(header).context(INVALID)?;
    let mut inputs = settings(&raw)?;
    // Only plain string controls. Never accept a path, code, binary or install instruction.
    ensure!(inputs == raw, "{INVALID}");
    inputs.as_object_mut().unwrap().remove("dataSha256");
    let (rows, output) = rest.split_once("\n// vez-result\n").context(INVALID)?;
    let mut data = String::new();
    for (i, row) in rows.lines().enumerate() {
        let value = row.strip_prefix(ROW).context(INVALID)?;
        ensure!(
            i < 4096
                && safe_line(value)
                && data.len() + value.len() + usize::from(i > 0) <= MAX_DATA,
            "{INVALID}"
        );
        if i > 0 {
            data.push('\n');
        }
        data.push_str(value);
    }
    let body = output.strip_suffix("\n// vez-end").context(INVALID)?;
    ensure!(
        !data.trim().is_empty()
            && !body.trim().is_empty()
            && !body
                .lines()
                .any(|s| s.trim() == END || s.trim_start().starts_with(HEADER)),
        "{INVALID}"
    );
    inputs["data"] = Value::String(data);
    validate(&inputs)?;
    Ok(Some(inputs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reusable_calculation_keeps_text_but_not_paths() -> Result<()> {
        let inputs = json!({"mode":"linear","data":"t,値,σ\r\n1,3,1\r\n2,5,2","x":"t","sigma":"σ","root":"/secret"});
        let saved = wrap(&inputs, "#table()", true)?;
        assert!(!saved.contains("secret"));
        let edited = saved.replace("2,5,2", "2,6,2");
        assert!(!stale(&saved));
        assert!(!stale(&saved.replace('\n', "\r\n")));
        assert!(stale(&edited));
        let restored = read(&edited)?.unwrap();
        assert!(!stale(&wrap(&restored, "#table()", false)?));
        assert_eq!(restored["data"], "t,値,σ\n1,3,1\n2,6,2");
        assert_eq!(restored["sigma"], "σ");
        assert!(read("x^2")?.is_none());
        assert!(read(&(saved.clone() + &saved)).is_err());
        assert!(read(saved.trim_end_matches('\n').trim_end_matches(END)).is_err());
        assert!(read(&saved.replace("\"mode\":", "\"file\":\"a\",\"mode\":")).is_err());
        Ok(())
    }

    #[test]
    fn rdkit_is_a_single_molecule_and_style() -> Result<()> {
        let molecule = json!({"mode":"rdkit","option":"color","data":"CCO"});
        let saved = wrap(&molecule, "#table()", false)?;
        assert_eq!(read(&saved)?, Some(molecule));
        assert!(read(&saved.replace("CCO", "CCO\n//|CC")).is_err());
        assert!(
            wrap(
                &json!({"mode":"rdkit","option":"color","data":"CC\nO"}),
                "x",
                false
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn no_hidden_code_or_silently_commented_suffix() {
        for data in ["a\u{2028}#panic()", "a\rb", "a\u{85}b"] {
            assert!(wrap(&json!({"mode":"line","data":data}), "x", false).is_err());
        }
        assert!(
            wrap(
                &json!({"mode":"line","data":"foo","file":"AA=="}),
                "x",
                false
            )
            .is_err()
        );
        for data in ["x".repeat(MAX_DATA + 1), "a\n".repeat(4097)] {
            assert!(wrap(&json!({"mode":"line","data":data}), "x", false).is_err());
        }
    }
}
