// SPDX-License-Identifier: GPL-3.0-or-later
use anyhow::{Context as _, Result};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command};
use vez_core::{ReferenceOptions, check, references, status};

fn diagnostics<'a>(report: &'a Value, code: &str) -> Vec<&'a Value> {
    report["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["code"] == code)
        .collect()
}
#[test]
fn context_and_duplicate_works_use_the_exact_declared_libraries() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let main = root.join("main.typ");
    fs::write(
        &main,
        "= Summary\n#include \"chapter.typ\"\n#bibliography((\"a.bib\", \"b.yml\"))",
    )?;
    fs::write(
        root.join("chapter.typ"),
        "== 試験\n前文。結果は 1.3 @abc と 1.4 です。次の文。\n#cite(<abc>)\n= Local <same>\n@same\n@missing",
    )?;
    fs::write(
        root.join("a.bib"),
        r#"@string{group = "Study"}
@article{abc,title=group # " A",author="Lee, J.",year=2020,doi="10.1234/SAMPLE",journal={J},file={private.pdf}}
@book{same, title={Uncited}}"#,
    )?;
    fs::write(
        root.join("b.yml"),
        "other:\n  type: Book\n  title: Another\n  serial-number: {doi: https://doi.org/10.1234/sample}\n",
    )?;
    let report = check(root, &main, &Value::Null, &Default::default(), None)?;
    assert_eq!(status(&report), 1);
    assert_eq!(report["coverage"]["bibliography"], "checked");
    assert_eq!(report["bibliography"], json!({"entries":3,"unused":2}));
    assert_eq!(diagnostics(&report, "VEZ_CITE_UNDEFINED").len(), 1);
    assert_eq!(diagnostics(&report, "VEZ_CITE_UNDEFINED")[0]["line"], 6);
    assert_eq!(diagnostics(&report, "VEZ_AMBIGUOUS_REF").len(), 1);
    assert_eq!(
        diagnostics(&report, "VEZ_BIB_DUPLICATE_WORK")[0]["match"],
        "doi"
    );
    assert_eq!(diagnostics(&report, "VEZ_BIB_MISSING_FIELD").len(), 2);
    let output = Command::new(env!("CARGO_BIN_EXE_vez"))
        .arg("refs")
        .arg(&main)
        .args(["--duplicates", "--context", "--json"])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let data: Value = serde_json::from_slice(&output.stdout)?;
    assert!(!data.to_string().contains("private.pdf"));
    let refs = &data["result"];
    assert_eq!(refs["entries"].as_array().unwrap().len(), 2);
    assert_eq!(refs["duplicates"][0]["match"], "doi");
    let entry = &refs["entries"][0];
    assert_eq!(entry["title"], "Study A");
    assert_eq!(entry["doi"], "10.1234/sample");
    let sites = entry["citations"].as_array().unwrap();
    assert_eq!(sites.len(), 2);
    assert_eq!(sites[0]["path"], "chapter.typ");
    assert_eq!(
        sites[0]["context"]["sentence"],
        "結果は 1.3 @abc と 1.4 です。"
    );
    assert_eq!(
        sites[0]["context"]["headingPath"],
        json!(["Summary", "試験"])
    );
    Ok(())
}

#[test]
fn changed_bibliography_and_duplicate_keys_use_the_unsaved_bytes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let main = root.join("main.typ");
    let bib = root.join("refs.bib");
    fs::write(
        &main,
        "#read(\"refs.bib\")\n@new\n#bibliography(\"refs.bib\")",
    )?;
    fs::write(&bib, "@book{old,title={Existing}}")?;
    let dirty = [(
        bib.clone(),
        "@book{new,title={Updated}}\n@book{new,title={Duplicate}}".to_string(),
    )]
    .into();
    let report = check(root, &main, &Value::Null, &dirty, None)?;
    assert_eq!(report["dirty"], true);
    assert_eq!(status(&report), 1);
    assert!(diagnostics(&report, "VEZ_CITE_UNDEFINED").is_empty());
    let hits = diagnostics(&report, "VEZ_BIB_DUPLICATE_KEY");
    assert_eq!(hits[0]["line"], 2);
    assert_eq!(hits[0]["related"]["line"], 1);
    assert_eq!(hits[0]["path"], "refs.bib");
    assert_eq!(fs::read_to_string(&bib)?, "@book{old,title={Existing}}");
    Ok(())
}

#[test]
fn dynamic_keys_and_unreadable_bibliographies_cannot_prove_absence() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let main = root.join("main.typ");
    let bib = root.join("refs.bib");
    fs::write(
        &main,
        "#let key = <a>\n#cite(key)\n@maybe\n#bibliography(\"refs.bib\")",
    )?;
    fs::write(&bib, "@book{a,title={Example}}")?;
    let report = check(root, &main, &Value::Null, &Default::default(), None)?;
    assert_eq!(report["coverage"]["bibliography"], "unverifiable");
    assert_eq!(
        diagnostics(&report, "VEZ_CITE_UNDEFINED")[0]["severity"],
        "warning"
    );
    assert_eq!(status(&report), 3);
    let refs = references(
        root,
        &main,
        &[],
        ReferenceOptions {
            unused: true,
            ..Default::default()
        },
    )?;
    assert_eq!(refs["entries"], json!([]));
    fs::write(&bib, "@article{a,")?;
    let report = check(root, &main, &Value::Null, &Default::default(), None)?;
    assert_eq!(diagnostics(&report, "VEZ_BIB_UNREADABLE").len(), 1);
    assert_eq!(status(&report), 3);
    Ok(())
}

#[test]
#[ignore = "runs with the bundled Tinymist"]
fn compiler_diagnostics_merge_at_the_correct_unicode_column() -> Result<()> {
    let exe = PathBuf::from(std::env::var_os("VEZ_TEST_TINYMIST").context("Missing compiler")?);
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let main = root.join("main.typ");
    fs::write(
        root.join("r.bib"),
        "@book{r,title={Example},year=2000,author={Writer}}",
    )?;
    for input in [
        "😀前 @test.",
        "#cite(<test>)",
        r#"See #cite(label("test"))"#,
        "#ref(<test>)",
    ] {
        fs::write(&main, format!("{input}\n#bibliography(\"r.bib\")"))?;
        let data = check(root, &main, &Value::Null, &Default::default(), Some(&exe))?;
        let errors: Vec<_> = data["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["severity"] == "error")
            .collect();
        assert_eq!(errors.len(), 1, "{input}: {errors:?}");
        assert_eq!(errors[0]["code"], "VEZ_CITE_UNDEFINED");
        assert_eq!(
            errors[0]["compiler"]["origin"], "tinymist",
            "{input}: {errors:?}"
        );
    }
    fs::write(
        &main,
        "#let hidden() = [@missing]\nText\n#bibliography(\"r.bib\")",
    )?;
    let data = check(root, &main, &Value::Null, &Default::default(), Some(&exe))?;
    assert_eq!(status(&data), 0);
    assert_eq!(
        diagnostics(&data, "VEZ_CITE_UNDEFINED")[0]["severity"],
        "warning"
    );
    Ok(())
}
