// SPDX-License-Identifier: GPL-3.0-or-later
use anyhow::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use vez_core::{check, compare, status};

#[test]
fn literal_claims_are_unique_static_and_exact() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let file = "章.typ";
    let main = root.join("main.typ");
    fs::write(&main, "= Study\n#include \"章.typ\"")?;
    fs::write(
        root.join(file),
        concat!(
            "// Rate 1.3 × 10^-3 mg.\r\n",
            "#if false [Rate 1.3 × 10^-3 mg.]\r\n",
            "🧪 Rate 1.3 × 10^-3 mg.\r\n",
            "値は 1.30 ± 0.2% です。\n",
            "Value 31.3 and 4.0. 7.1 here. 7.1 here.\n",
            "\x60Raw 2.4\x60\n",
            "Test $1.3 times 10^(-3)$\n",
            "#let suggestion = [Option 1.3]\n",
        ),
    )?;
    fs::write(
        root.join("table.csv"),
        "name,reading\nx,0.0013\ny,1.3±0.20%\nz,1.30%\n",
    )?;
    let mut checks = Vec::new();
    for (id, claim, row) in [
        ("a", "Rate 1.3 × 10^-3", 2),
        ("b", "値は 1.30 ± 0.2%", 3),
        ("c", "値は 1.30 ± 0.2%", 4),
        ("d", "7.1 here", 2),
        ("e", "1.3 and", 2),
        ("f", "Raw 2.4", 2),
        ("g", "Value 31.3 and 4.0", 2),
        ("h", "1.3 times 10^(-3)", 2),
        ("i", "Option 1.3", 2),
    ] {
        checks.push(
            json!({"id":id,"file":file,"claim":claim,"csv":"table.csv","row":row,"column":2}),
        );
    }
    let manifest = root.join("main.vez.json");
    fs::write(
        &manifest,
        serde_json::to_vec(&json!({"schema":2,"checks":checks}))?,
    )?;
    let report = check(
        root,
        &main,
        &json!({"strict":true}),
        &Default::default(),
        None,
    )?;
    let findings = &report["findings"];
    let expected = [
        "csv_value_match",
        "csv_value_match",
        "value_mismatch",
        "claim_ambiguous",
        "claim_missing",
        "claim_missing",
        "claim_not_numeric",
        "csv_value_match",
        "claim_missing",
    ];
    for (i, reason) in expected.into_iter().enumerate() {
        assert_eq!(findings[i]["reason"], reason, "{}", findings[i]);
    }
    assert_eq!(findings[0]["line"], 3);
    assert_eq!(findings[0]["column"], 8);
    assert_eq!(findings[1]["column"], 4);
    assert_eq!(status(&report), 1);
    assert_eq!(report["coverage"]["pdfQuote"], "not_run");
    Ok(())
}

#[test]
fn no_remote_files_or_citations_from_a_different_paragraph() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let main = root.join("main.typ");
    let pdf = b"%PDF-1.7\nsynthetic";
    fs::write(root.join("source.pdf"), pdf)?;
    fs::write(
        &main,
        "= Trial\nRate 1.30.\n@key\n\nSecond 1.30.\n\n@key\n\nThird 1.30.\n#if false [@key]\n",
    )?;
    let call = |file: &str, claim: &str, quote: &str| -> Result<Value> {
        fs::write(
            root.join("main.vez.json"),
            serde_json::to_vec(&json!({"schema":2,"checks":[
                {"id":"claim","file":file,"claim":claim,"cite":"key","value":"1.3","pdf":"source.pdf",
                "page":1,"sha256":format!("{:x}",Sha256::digest(pdf)),"quote":quote}
            ]}))?,
        )?;
        check(root, &main, &Value::Null, &Default::default(), None)
    };
    let a = call("main.typ", "Rate 1.30", "The rate is 1.30.")?;
    assert_eq!(a["findings"][0]["observed"], "1.30");
    assert_eq!(a["findings"][0]["state"], "unverifiable");
    if !vez_core::companion::has_pdf() {
        assert_eq!(a["coverage"]["pdfQuote"], "not_run");
        assert_eq!(a["findings"][0]["reason"], "pdf_worker_unavailable");
    }
    for claim in ["Second 1.30", "Third 1.30"] {
        assert_eq!(
            call("main.typ", claim, "The rate is 1.3.")?["findings"][0]["reason"],
            "citation_missing"
        );
    }
    assert_eq!(
        call("main.typ", "Rate 1.30", "Result 1.3%.")?["findings"][0]["reason"],
        "quote_value_missing"
    );
    assert_eq!(
        call("other.typ", "Rate 1.30", "1.3")?["findings"][0]["reason"],
        "claim_file_missing"
    );
    for outside in ["../other.typ", "/other.typ", "other.csv", "c:/other.typ"] {
        assert!(call(outside, "Rate 1.30", "1.3").is_err());
    }
    Ok(())
}

#[test]
fn same_id_may_only_resolve_the_same_claim() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let main = root.join("main.typ");
    fs::write(root.join("source.csv"), "0.0013\n")?;
    let run = |claim: &str| -> Result<Value> {
        fs::write(&main, claim)?;
        fs::write(
            root.join("main.vez.json"),
            serde_json::to_vec(&json!({"schema":2,"checks":[
                {"id":"rate","file":"main.typ","claim":claim,"csv":"source.csv","row":1,"column":1}
            ]}))?,
        )?;
        check(root, &main, &json!({}), &Default::default(), None)
    };
    let old = run("Rate 1.4e-3 mg")?;
    assert_eq!(
        compare(&old, &run("Rate 1.3e-3 mg")?)?[0]["change"],
        "resolved"
    );
    assert_eq!(
        compare(&old, &run("Different 1.3e-3 mg")?)?[0]["change"],
        "recheck"
    );
    Ok(())
}

#[test]
fn wrapped_claims_select_one_quantity_without_crossing_hidden_content() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let main = root.join("main.typ");
    fs::write(
        &main,
        "Results improved from 65% to\r\n  84% overall.\n\
        Hidden // comment\n84% overall.\nSkipped #if false [invisible]\n84% overall.\n\
        Split\n\n84% overall.\nAgain 84% then 84%.\n",
    )?;
    fs::write(root.join("data.csv"), "84%")?;
    let checks=[("a","Results improved from 65% to 84% overall.","84%"),
        ("b","Hidden 84% overall.","84%"), ("c","Skipped 84% overall.","84%"),
        ("d","Split 84% overall.","84%"),("e","Again 84% then 84%.","84%"),
        ("f","Results improved from 65% to 84% overall.","4%")].map(|(id,claim,observed)|
            json!({"id":id,"file":"main.typ","claim":claim,"observed":observed,"csv":"data.csv","row":1,"column":1}));
    fs::write(
        root.join("main.vez.json"),
        json!({"schema":2,"checks":checks}).to_string(),
    )?;
    let result = check(root, &main, &Value::Null, &Default::default(), None)?;
    let items = result["findings"].as_array().unwrap();
    assert_eq!(items[0]["reason"], "csv_value_match", "{items:?}");
    assert_eq!(items[0]["line"], 2);
    assert_eq!(items[0]["column"], 3);
    for item in &items[1..] {
        assert_eq!(item["state"], "unverifiable", "{item}");
    }
    Ok(())
}

#[test]
fn batch_table_uses_static_cells_and_one_finding() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let main = root.join("main.typ");
    let source = r#"#figure(table(columns: 2,
        table.header([Item], [#text(weight: "bold", "Reading")]),
        [A], [#text("1.30")],
        [B], [25%],
        [C], [17]), caption:[Test]) <values>
    "#;
    fs::write(
        root.join("data.csv"),
        "name,value\r\nA,1.3\r\nB,24%\r\nC,16\r\n",
    )?;
    fs::write(
        root.join("main.vez.json"),
        json!({"schema":2,"checks":[
            {"id":"measurements","table":"values","csv":"data.csv","headerRows":1}
        ]})
        .to_string(),
    )?;
    let run = |s: &str| -> Result<Value> {
        fs::write(&main, s)?;
        check(
            root,
            &main,
            &json!({"strict":true}),
            &Default::default(),
            None,
        )
    };
    let report = run(source)?;
    let findings = report["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    let item = &findings[0];
    assert_eq!(item["kind"], "table");
    assert_eq!(item["mismatchCount"], 2, "{item}");
    assert_eq!(item["expected"], "24%");
    assert_eq!(item["observed"], "25%");
    assert_eq!(item["evidence"]["row"], 3);
    assert_eq!(item["evidence"]["csvColumn"], 2);
    assert_eq!(status(&report), 1);
    let direct =
        run("#table(columns: (1fr,1fr),[Item],[Value],[A],[1.30],[B],[24%],[C],[16]) <values>")?;
    assert_eq!(direct["findings"][0]["state"], "consistent", "{direct}");
    assert_eq!(compare(&report, &direct)?[0]["change"], "resolved");
    for text in [
        source.replace("[25%]", "[#foo]"),
        source.replace("[C], [17]", "[C]"),
        format!("{source}\n{source}"),
        format!("#if false [{source}]"),
    ] {
        let report = run(&text)?;
        assert_eq!(report["findings"][0]["state"], "unverifiable", "{report}");
    }
    Ok(())
}

#[test]
fn research_outputs_track_dirty_sources_and_never_follow_external_paths() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let main = root.join("main.typ");
    let file = root.join("raw.csv");
    let hash = format!("{:x}", Sha256::digest(b"x,y\n2,4"));
    let block = format!(
        "// vez-research-v1 {{\"mode\":\"line\",\"dataSha256\":\"{hash}\"}}\r\n//|x,y\r\n//|2,4\r\n// vez-result\r\nOutput\r\n// vez-end"
    );
    fs::write(&main, &block)?;
    fs::write(&file, "x,y\n2,4")?;
    fs::write(root.join("output.svg"), "<svg/>")?;
    let manifest = root.join("main.vez.json");
    let save = |source: &str| {
        fs::write(&manifest,json!({"schema":2,"outputs":[{"id":"fig2","artifact":"output.svg","sources":{(source):hash}}]}).to_string())
    };
    save("raw.csv")?;
    let inspect = |buffers: &std::collections::BTreeMap<_, _>| {
        check(root, &main, &json!({"strict":true}), buffers, None)
    };
    let report = inspect(&Default::default())?;
    assert_eq!(status(&report), 0, "{report}");
    assert!(report["files"]["raw.csv"]["sha256"].is_string());
    assert!(report["files"]["output.svg"]["sha256"].is_string());
    let edits = [
        (file.clone(), "x,y\n2,5".to_owned()),
        (main.clone(), block.replace("2,4", "2,6")),
    ]
    .into_iter()
    .collect();
    let stale = inspect(&edits)?;
    assert_eq!(status(&stale), 1, "{stale}");
    assert_eq!(
        stale["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["code"] == "VEZ_STALE_RESEARCH_OUTPUT")
            .count(),
        2
    );
    fs::write(file, "x,y\n2,7")?;
    assert!(vez_core::revalidate(root, &report).is_err());
    save("../other.csv")?;
    assert!(inspect(&Default::default()).is_err());
    Ok(())
}
