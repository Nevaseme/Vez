// SPDX-License-Identifier: GPL-3.0-or-later
use anyhow::Result;
use serde_json::{Value, json};
use std::{fs, process::Command};
use vez_core::{check, status};

fn count(report: &Value, code: &str) -> usize {
    report["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == code)
        .count()
}

#[test]
fn manuscript_checks_ignore_code_strings_and_raw_blocks() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let main = root.join("main.typ");
    fs::write(
        &main,
        r#"#let demo = "図999 TODO Figure 10 and 11kg"
`TODO Fig. 2`
#if false [Table 7 TODO]
= Heading <repeat>
= Title <repeat>
Figure 1 and 式(2) refer to 表 3.
12 kg and 13kg. 4 μm and 2 µm. 51 ℃ and 52 °C.
// TODO finish
#highlight[Words]
#figure[Body] <unused>
#figure([Body],caption:[Example]) <valid>
@valid
"#,
    )?;
    let report = check(root, &main, &json!({}), &Default::default(), None)?;
    assert_eq!(status(&report), 0, "{}", report["diagnostics"]);
    for (code, n) in [
        ("VEZ_DRAFT_MARKER", 2),
        ("VEZ_HARDCODED_REF", 3),
        ("VEZ_UNIT_CONSISTENCY", 3),
        ("VEZ_FIGURE_NO_CAPTION", 1),
        ("VEZ_LABEL_UNUSED", 1),
        ("VEZ_LABEL_DUPLICATE", 0),
    ] {
        assert_eq!(count(&report, code), n, "{code} {}", report["diagnostics"]);
    }
    let strict = check(
        root,
        &main,
        &json!({"checks":"duplicate-labels","strict":true}),
        &Default::default(),
        None,
    )?;
    assert_eq!(status(&strict), 1);
    assert_eq!(count(&strict, "VEZ_LABEL_DUPLICATE"), 1);
    assert_eq!(strict["diagnostics"].as_array().unwrap().len(), 1);
    assert_ne!(report["revision"], strict["revision"]);
    Ok(())
}
#[test]
fn duplicate_labels_consider_references_across_chapters_and_evidence() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let main = root.join("main.typ");
    fs::write(&main, "#include \"chap.typ\"\n#ref(<x>)\n@z\n")?;
    fs::write(
        root.join("chap.typ"),
        "Text <x>\nText <x>\nText <y>\nText <y>\nText <z>\nText <z>",
    )?;
    let report = check(root, &main, &Value::Null, &Default::default(), None)?;
    assert_eq!(count(&report, "VEZ_LABEL_DUPLICATE"), 2);
    assert_eq!(status(&report), 0);
    fs::write(
        root.join("main.vez.json"),
        r#"{"schema":1,"checks":[{"id":"claim","anchor":"y","csv":"data.csv","row":1,"column":1}]}"#,
    )?;
    fs::write(root.join("data.csv"), "1,3\n")?;
    let report = check(root, &main, &Value::Null, &Default::default(), None)?;
    assert_eq!(count(&report, "VEZ_LABEL_DUPLICATE"), 3);
    Ok(())
}
#[test]
fn agent_can_request_strict_checks_and_compare_without_copying_old_details() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let main = dir.path().join("main.typ");
    fs::write(&main, "= Title\nTODO Table 5")?;
    let run = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_vez"))
            .current_dir(dir.path())
            .args(["check", "main.typ", "--source-only", "--strict", "--json"])
            .args(extra)
            .output()
    };
    let old = run(&["--checks", "draft"])?;
    assert_eq!(
        old.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&old.stdout)
    );
    fs::write(dir.path().join("prev.json"), old.stdout)?;
    fs::write(&main, "= Title\nTable 5")?;
    let now = run(&["--checks", "draft", "--compare", "prev.json"])?;
    assert!(now.status.success());
    let report: Value = serde_json::from_slice(&now.stdout)?;
    assert_eq!(report["conditions"]["checks"], json!(["draft"]));
    assert_eq!(report["diagnosticDiff"]["removed"], 1);
    assert_eq!(report["diagnosticDiff"]["added"], 0);
    let changed: Value = serde_json::from_slice(&run(&["--compare", "prev.json"])?.stdout)?;
    assert_eq!(changed["diagnosticDiff"]["comparable"], false);
    for checks in ["unknown", "draft,draft", "default,draft", "units,"] {
        assert_eq!(run(&["--checks", checks])?.status.code(), Some(2));
    }
    Ok(())
}
