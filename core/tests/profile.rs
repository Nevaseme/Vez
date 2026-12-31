// SPDX-License-Identifier: GPL-3.0-or-later
use anyhow::Result;
use serde_json::{Value, json};
use std::{fs, process::Command};
use vez_core::{check, revalidate, status};

#[test]
fn static_limits_use_chapter_order_and_keep_private_terms_out_of_output() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let main = root.join("main.typ");
    fs::write(
        &main,
        "= 要旨 <a>\r\nあ い\r\n#include \"part.typ\"\n= Discussion\nabc\n#bibliography(\"refs.bib\")",
    )?;
    fs::write(
        root.join("part.typ"),
        "== Details\nうえ\n// Sample Name\n#if false [Sample Name]\n#let author = \"Sample Name\"\n",
    )?;
    fs::write(
        root.join("refs.bib"),
        "@book{unused, title={Book}, year=2020, author={Example}}",
    )?;
    fs::create_dir_all(root.join(".vez/profiles"))?;
    let rules = root.join(".vez/profiles/匿名.json");
    fs::write(
        &rules,
        serde_json::to_vec(&json!({
            "schema":1,"requiredHeadings":["discussion","Results","要旨"],
            "forbiddenTerms":["Sample Name"],"forbidUnusedReferences":true,
            "maxCharacters":6,"maxAbstractCharacters":3
        }))?,
    )?;
    let report = check(
        root,
        &main,
        &json!({"profile":"匿名"}),
        &Default::default(),
        None,
    )?;
    assert_eq!(
        report["profileCounts"],
        json!({"bodyCharacters":7,"abstractCharacters":4})
    );
    assert_eq!(report["coverage"]["profile"], "checked");
    assert_eq!(status(&report), 0);
    assert_eq!(
        report["conditions"]["profile"]["sha256"],
        report["files"][".vez/profiles/匿名.json"]["sha256"]
    );
    assert!(!report.to_string().contains("Sample Name"));
    let warnings = report["diagnostics"].as_array().unwrap();
    for code in [
        "VEZ_HEADING_MISSING",
        "VEZ_FORBIDDEN_TERM",
        "VEZ_CHARACTER_LIMIT",
        "VEZ_ABSTRACT_LIMIT",
        "VEZ_UNUSED_REFERENCES",
    ] {
        assert_eq!(
            warnings.iter().filter(|w| w["code"] == code).count(),
            1,
            "{code} {warnings:?}"
        );
    }
    let id = warnings
        .iter()
        .find(|w| w["code"] == "VEZ_FORBIDDEN_TERM")
        .unwrap();
    assert_eq!(id["path"], "part.typ");
    assert_eq!(id["line"], 5);
    let output = Command::new(env!("CARGO_BIN_EXE_vez"))
        .current_dir(root)
        .args([
            "check",
            "main.typ",
            "--source-only",
            "--profile",
            ".vez/profiles/匿名.json",
            "--strict",
            "--json",
        ])
        .output()?;
    assert_eq!(output.status.code(), Some(1));
    let result: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(result["diagnostics"], report["diagnostics"]);
    let edit = [(rules.clone(), r#"{"schema":1,"minPages":1}"#.into())]
        .into_iter()
        .collect();
    let dirty = check(root, &main, &json!({"profile":"匿名"}), &edit, None)?;
    assert_eq!(dirty["dirty"], true);
    assert_eq!(dirty["coverage"]["profile"], "unverifiable");
    assert_eq!(status(&dirty), 3);
    fs::write(&rules, "{}")?;
    assert!(revalidate(root, &report).is_err());
    Ok(())
}

#[test]
fn profiles_never_escape_or_ignore_unsupported_rules() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("project");
    fs::create_dir(&root)?;
    let main = root.join("main.typ");
    fs::write(&main, "= Title")?;
    let outside = dir.path().join("rules.json");
    fs::write(&outside, r#"{"schema":1,"maxPages":10}"#)?;
    let run = |path: &str| {
        check(
            &root,
            &main,
            &json!({"profile":path}),
            &Default::default(),
            None,
        )
    };
    for path in [
        "../rules.json",
        "..\\rules.json",
        "//host/f.json",
        "c:rules.json",
        outside.to_str().unwrap(),
        "main.typ",
        "",
    ] {
        assert!(run(path).is_err(), "{path}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, root.join("alias.json"))?;
        assert!(run("alias.json").is_err());
    }
    for invalid in [
        r#"{"schema":1,"minPages":3,"maxPages":2}"#,
        r#"{"schema":1,"maxPages":2,"other":true}"#,
        r#"{"schema":1,"schema":1,"maxPages":2}"#,
        r#"{"schema":1,"forbiddenTerms":[""]}"#,
        r#"{"schema":1,"paper":"invalid"}"#,
    ] {
        fs::write(root.join("bad.json"), invalid)?;
        assert!(run("bad.json").is_err());
    }
    Ok(())
}

#[test]
fn both_manuals_ship_the_same_valid_profile() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let main = root.join("main.typ");
    fs::write(&main, "= Abstract\nText\n= Methods\n= Results")?;
    let mut previous = None;
    for doc in [
        include_str!("../../docs/commands.md"),
        include_str!("../../docs/commands.ja.md"),
    ] {
        let sample = doc
            .split("<a id=\"submission\">")
            .nth(1)
            .unwrap()
            .split("```json")
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap();
        let json: Value = serde_json::from_str(sample)?;
        if let Some(earlier) = previous.replace(json) {
            assert_eq!(Some(&earlier), previous.as_ref());
        }
        fs::write(root.join("test.json"), sample)?;
        let report = check(
            root,
            &main,
            &json!({"profile":"test.json"}),
            &Default::default(),
            None,
        )?;
        assert_eq!(status(&report), 3);
        assert_eq!(report["profileCounts"]["abstractCharacters"], 4);
    }
    Ok(())
}
