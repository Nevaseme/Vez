// SPDX-License-Identifier: GPL-3.0-or-later
//! Cross the executable boundary and pass its JSON through the actual loader
//! used by the Zed action. No editor state, Python or network is needed here.
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use vez_core as paper;
#[path = "../../src/paper_reader.rs"]
mod reader;

struct Paper {
    _temp: tempfile::TempDir,
    root: PathBuf,
    main: PathBuf,
    chapter: PathBuf,
}

const RESULTS: &str = "== 結果\r\n実験🧪 #cite(label(\"a/b\"))\r\n#figure(table(columns: 2, [x], [y]), caption: [Table]) <tab>\r\n@tab\r\n";

impl Paper {
    fn new() -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("試料 1");
        fs::create_dir_all(root.join("章"))?;
        fs::create_dir(root.join("fonts"))?;
        let main = root.join("main.typ");
        let chapter = root.join("章/結果.typ");
        fs::write(
            &main,
            concat!(
                "= Study\n#assert(sys.inputs.group == \"A B\")\n",
                "#include \"章/intro.typ\"\n#include \"章/結果.typ\"\n",
                "#let data = csv(\"measurements.csv\")\n#let original = read(\"source.pdf\", encoding: none)\n",
                "#bibliography(\"refs.bib\")\n"
            ),
        )?;
        fs::write(root.join("章/intro.typ"), "== Background\n// @unused\n")?;
        fs::write(&chapter, RESULTS)?;
        fs::write(
            root.join("refs.bib"),
            "@book{a/b, author={Example}, title={Study}, year={2020}}",
        )?;
        fs::write(root.join("measurements.csv"), "x,y\n1,2\n2,4\n")?;
        Ok(Self {
            _temp: temp,
            root,
            main,
            chapter,
        })
    }

    fn cli(&self, exe: Option<&Path>, exit: i32) -> Result<Value> {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_vez"));
        cmd.current_dir(&self.root).args([
            "check",
            "main.typ",
            "--json",
            "--ignore-system-fonts",
            "--input",
            "group=A B",
            "--font-path",
            "fonts",
        ]);
        match exe {
            Some(path) => cmd.arg("--tinymist").arg(path),
            None => cmd.arg("--source-only"),
        };
        let output = cmd.output()?;
        let report: Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(
            output.status.code(),
            Some(exit),
            "{report}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        fs::write(self.root.join("report.json"), output.stdout)?;
        Ok(report)
    }

    fn editor(&self, exe: Option<&Path>, dirty: &BTreeMap<PathBuf, String>) -> Result<Value> {
        reader::inspect(
            &self.root,
            &self.main,
            &json!({"inputs":{"group":"A B"},"system":false,"fonts":["$root/fonts"]}),
            dirty,
            || Ok(exe.expect("source-only must not run Tinymist").into()),
            Some(self.root.join("report.json")),
        )
    }
}

#[test]
fn standalone_quotes_reopen_but_comparison_uses_current_worker() -> Result<()> {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX, EXE_SUFFIX};
    // Run the reader in its own bundle. Never modify the shared test directory
    // or invoke a fake executable: a changed PDF is rejected before extraction.
    if std::env::var_os("VEZ_TEST_QUOTE_BUNDLE").is_none() {
        let bundle = tempfile::tempdir()?;
        let exe = bundle.path().join(format!("reader{EXE_SUFFIX}"));
        fs::copy(std::env::current_exe()?, &exe)?;
        fs::write(bundle.path().join(format!("vez-pdf{EXE_SUFFIX}")), [])?;
        fs::write(
            bundle
                .path()
                .join(format!("{DLL_PREFIX}pdfium{DLL_SUFFIX}")),
            [],
        )?;
        let status = Command::new(exe)
            .env("VEZ_TEST_QUOTE_BUNDLE", "1")
            .args([
                "--exact",
                "standalone_quotes_reopen_but_comparison_uses_current_worker",
            ])
            .status()?;
        assert!(status.success());
        return Ok(());
    }
    let p = Paper::new()?;
    fs::write(&p.main, "Rate 1.3 @study\n#bibliography(\"refs.bib\")")?;
    fs::write(
        p.root.join("refs.bib"),
        "@book{study, title={Study}, author={A}, year={2020}}",
    )?;
    fs::write(p.root.join("source.pdf"), "%PDF-1.7\nchanged")?;
    let manifest = json!({"schema":2,"checks":[{
        "id":"rate","file":"main.typ","claim":"Rate 1.3","cite":"study",
        "pdf":"source.pdf","page":1,"quote":"Rate 1.3","value":"1.3","sha256":"0".repeat(64)
    }]});
    fs::write(p.root.join("main.vez.json"), manifest.to_string())?;
    let dirty = BTreeMap::new();
    let saved = paper::check(&p.root, &p.main, &json!({"pdfQuote":false}), &dirty, None)?;
    assert_eq!(saved["conditions"]["pdfQuote"], false);
    let path = p.root.join("report.json");
    fs::write(&path, saved.to_string())?;
    let no_compile = || panic!("source-only report");
    let opened = reader::inspect(
        &p.root,
        &p.main,
        &Value::Null,
        &dirty,
        no_compile,
        Some(path.clone()),
    )?;
    assert_eq!(opened, saved);
    let compared = reader::compare(&p.root, &p.main, &Value::Null, &dirty, no_compile, path)?;
    let fresh = paper::check(&p.root, &p.main, &Value::Null, &dirty, None)?;
    assert_eq!(compared["conditions"]["pdfQuote"], true);
    assert_eq!(compared["revision"], fresh["revision"]);
    assert_eq!(compared["comparison"], paper::compare(&saved, &fresh)?);
    Ok(())
}

#[test]
fn missing_then_added_dependency_and_forged_location() -> Result<()> {
    let p = Paper::new()?;
    let report = p.cli(None, 1)?;
    assert_eq!(report["diagnostics"][0]["code"], "VEZ_MISSING_DEPENDENCY");
    assert_eq!(report, p.editor(None, &BTreeMap::new())?);
    assert!(report["success"].is_null());
    fs::write(p.root.join("source.pdf"), b"unreadable")?;
    assert!(p.editor(None, &BTreeMap::new()).is_err());
    let mut report = p.cli(None, 0)?;
    assert_eq!(report, p.editor(None, &BTreeMap::new())?);
    report["citations"][0]["path"] = json!("../outside.typ");
    fs::write(p.root.join("report.json"), serde_json::to_vec(&report)?)?;
    assert!(p.editor(None, &BTreeMap::new()).is_err());
    Ok(())
}

#[test]
fn no_external_packages_or_dynamic_files_in_automatic_check() -> Result<()> {
    let p = Paper::new()?;
    fs::write(
        &p.main,
        "#import \"@preview/example:0.1.0\": *\n#let path = \"other.typ\"\n#include path",
    )?;
    let report = p.cli(None, 3)?;
    assert_eq!(report["coverage"]["structure"], "unverifiable");
    assert_eq!(
        report["conditions"]["packages"][0],
        "@preview/example:0.1.0"
    );
    assert_eq!(report["unresolved"].as_array().unwrap().len(), 2);
    Ok(())
}

#[test]
#[ignore = "uses the pinned Tinymist"]
fn cli_and_editor_agree_before_and_after_an_error() -> Result<()> {
    let exe = PathBuf::from(std::env::var_os("VEZ_TEST_TINYMIST").unwrap());
    let p = Paper::new()?;
    fs::write(p.root.join("original.typ"), "Control group: 1.3 times.")?;
    let mut compile = Command::new(env!("CARGO_BIN_EXE_vez"));
    compile
        .current_dir(&p.root)
        .args([
            "compile",
            "original.typ",
            "--ignore-system-fonts",
            "-o",
            "source.pdf",
            "--tinymist",
        ])
        .arg(&exe);
    assert!(compile.status()?.success());
    let pdf = fs::read(p.root.join("source.pdf"))?;
    assert!(pdf.starts_with(b"%PDF-"));
    let report = p.cli(Some(&exe), 0)?;
    assert_eq!(report, p.editor(Some(&exe), &BTreeMap::new())?);
    assert_eq!(report["headings"].as_array().unwrap().len(), 3);
    assert_eq!(report["headings"][2]["value"], "結果");
    assert_eq!(report["citations"].as_array().unwrap().len(), 1);
    let cite = &report["citations"][0];
    assert_eq!(cite["value"], "a/b");
    assert_eq!(cite["path"], "章/結果.typ");
    assert_eq!(cite["line"], 2);
    assert_eq!(cite["column"], 5);
    assert_eq!(
        &RESULTS[cite["start"].as_u64().unwrap() as usize..cite["end"].as_u64().unwrap() as usize],
        "#cite(label(\"a/b\"))"
    );
    assert_eq!(report["references"][0]["value"], "tab");
    assert_eq!(report["conditions"]["inputs"]["group"], "A B");
    let error = "== 変更\r\n日本語🧪 #bad\r\n";
    let dirty = BTreeMap::from([(p.chapter.clone(), error.to_string())]);
    assert!(p.editor(Some(&exe), &dirty).is_err());
    let draft = paper::check(
        &p.root,
        &p.main,
        &json!({"system":false,"inputs":{"group":"A B"},"fonts":["fonts"]}),
        &dirty,
        Some(&exe),
    )?;
    assert_eq!(draft["dirty"], true);
    assert_ne!(draft["revision"], report["revision"]);
    assert_eq!(fs::read_to_string(&p.chapter)?, RESULTS);
    fs::write(&p.chapter, error)?;
    assert!(p.editor(Some(&exe), &BTreeMap::new()).is_err());
    let broken = p.cli(Some(&exe), 1)?;
    assert_eq!(broken, p.editor(Some(&exe), &BTreeMap::new())?);
    assert_ne!(draft["revision"], broken["revision"]);
    assert_eq!(draft["diagnostics"], broken["diagnostics"]);
    let diag = broken["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["severity"] == "error")
        .unwrap();
    assert_eq!(diag["path"], "章/結果.typ");
    assert_eq!(diag["line"], 2);
    assert_eq!(diag["column"], 7);
    fs::write(p.root.join("measurements.csv"), "x,y\n1,3\n2,6\n")?;
    assert!(paper::revalidate(&p.root, &broken).is_err());
    assert!(p.editor(Some(&exe), &BTreeMap::new()).is_err());
    fs::write(p.root.join("original.typ"), "#bad")?;
    assert_eq!(compile.output()?.status.code(), Some(1));
    assert_eq!(fs::read(p.root.join("source.pdf"))?, pdf);
    assert!(!p.root.join("main.pdf").exists());
    Ok(())
}

#[test]
fn changed_settings_and_fresh_copy_of_the_project() -> Result<()> {
    let paper = Paper::new()?;
    let other = Paper::new()?;
    let saved = paper.cli(None, 1)?;
    assert_eq!(saved, other.cli(None, 1)?);
    let changed = paper::check(
        &paper.root,
        &paper.main,
        &json!({"system":false,"fonts":["fonts"],"inputs":{"group":"B"}}),
        &Default::default(),
        None,
    )?;
    assert_ne!(saved["revision"], changed["revision"]);
    assert!(paper::verify(&saved, &changed).is_err());
    let font = paper.root.join("fonts/demo.ttf");
    fs::write(&font, b"asset v1")?;
    let old = paper.cli(None, 1)?;
    fs::write(&font, b"asset v2")?;
    assert!(paper::revalidate(&paper.root, &old).is_err());
    assert!(paper.editor(None, &BTreeMap::new()).is_err());
    Ok(())
}

#[test]
#[ignore = "uses the pinned Tinymist"]
fn protect_existing_pdf_including_ambiguous_or_incomplete_reports() -> Result<()> {
    let exe = std::env::var_os("VEZ_TEST_TINYMIST").unwrap();
    let p = Paper::new()?;
    let pdf = p.root.join("Source.pdf");
    fs::write(&pdf, b"original")?;
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_vez"));
    cmd.current_dir(&p.root)
        .args([
            "compile",
            "main.typ",
            "--json",
            "--ignore-system-fonts",
            "-o",
            "Source.pdf",
            "--tinymist",
        ])
        .arg(exe);
    let mut cases = vec![
        ("#let orig = read(\"Source.pdf\",encoding:none)\nText", 2),
        ("#if false { include \"absent.typ\" }\nText", 1),
        ("#let ref(key) = cite(key)\nText", 3),
        ("#let name = \"chapter.typ\"\n#include name", 3),
    ];
    if p.root.join("source.pdf").exists() {
        cases.push(("#let orig = read(\"source.pdf\",encoding:none)\nText", 2));
    }
    for (source, exit) in cases {
        fs::write(&p.main, source)?;
        let out = cmd.output()?;
        assert_eq!(
            out.status.code(),
            Some(exit),
            "{}: {}",
            source,
            String::from_utf8_lossy(&out.stdout)
        );
        assert_eq!(fs::read(&pdf)?, b"original");
        assert!(
            !fs::read_dir(&p.root)?
                .flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with(".vez-"))
        );
    }
    Ok(())
}

#[test]
#[ignore = "uses the pinned Tinymist"]
fn author_checks_two_claims_and_compares_a_correction() -> Result<()> {
    use sha2::{Digest, Sha256};
    let exe = PathBuf::from(std::env::var_os("VEZ_TEST_TINYMIST").unwrap());
    let p = Paper::new()?;
    let source = p.root.join("source.pdf");
    fs::write(p.root.join("original.typ"), "Control group: 1.3 times.")?;
    let original = Command::new(env!("CARGO_BIN_EXE_vez"))
        .current_dir(&p.root)
        .args([
            "compile",
            "original.typ",
            "--ignore-system-fonts",
            "-o",
            "source.pdf",
            "--tinymist",
        ])
        .arg(&exe)
        .output()?;
    assert!(original.status.success());
    let hash = format!("{:x}", Sha256::digest(fs::read(&source)?));
    let manifest = json!({"schema":1,"checks":[
       {"id":"speed","anchor":"rate","cite":"a/b","pdf":"source.pdf","page":1,
        "quote":"Control group: 1.3 times.","value":"1.3","sha256":hash},
       {"id":"result","anchor":"measured","csv":"measurements.csv","row":3,"column":2}
    ]});
    let draft = |rate: &str, y: &str| {
        format!(
            "== Results\n反応速度は #box[{rate}] <rate> 倍 #cite(label(\"a/b\"))\n\n測定値は #box[{y}] <measured>\n"
        )
    };
    fs::write(&p.chapter, draft("3", "2"))?;
    fs::write(
        &p.main,
        "= Study\n#include \"章/結果.typ\"\n#bibliography(\"refs.bib\")",
    )?;
    let without = p.cli(None, 0)?;
    fs::write(p.root.join("main.vez.json"), serde_json::to_vec(&manifest)?)?;
    assert!(paper::revalidate(&p.root, &without).is_err());
    let old = p.cli(Some(&exe), 0)?;
    assert_eq!(old, p.editor(Some(&exe), &Default::default())?);
    assert_eq!(old["findings"][0]["state"], "candidate");
    assert_eq!(old["findings"][1]["state"], "candidate");

    let previous = p.root.join("report.json");
    fs::write(&p.chapter, draft("1.3", "4"))?;
    assert!(p.editor(Some(&exe), &Default::default()).is_err());
    let output = Command::new(env!("CARGO_BIN_EXE_vez"))
        .current_dir(&p.root)
        .args([
            "check",
            "main.typ",
            "--compare",
            "report.json",
            "--input",
            "group=A B",
            "--font-path",
            "fonts",
            "--ignore-system-fonts",
            "--json",
            "--tinymist",
        ])
        .arg(&exe)
        .output()?;
    let cli: Value = serde_json::from_slice(&output.stdout)?;
    assert!(output.status.success(), "{cli}");
    let options = json!({"system":false,"fonts":["fonts"],"inputs":{"group":"A B"}});
    let fresh = reader::compare(
        &p.root,
        &p.main,
        &options,
        &Default::default(),
        || Ok(exe.clone()),
        previous.clone(),
    )?;
    assert_eq!(fresh, cli);
    let changes = fresh["comparison"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().all(|c| c["change"] == "resolved"));
    fs::write(p.root.join("measurements.csv"), "x,y\n1,3\n2,6\n")?;
    fs::write(&source, b"%PDF-1.7\nreplaced")?;
    let changed = reader::compare(
        &p.root,
        &p.main,
        &options,
        &Default::default(),
        || Ok(exe.clone()),
        previous,
    )?;
    assert_eq!(changed["findings"][0]["reason"], "pdf_changed");
    assert_eq!(changed["findings"][1]["expected"], "6");
    assert!(
        changed["comparison"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["change"] == "recheck")
    );
    Ok(())
}

#[test]
fn oversized_measurement_keeps_other_checks_available() -> Result<()> {
    let p = Paper::new()?;
    fs::write(&p.main, "#box[4] <m>")?;
    fs::write(
        p.root.join("main.vez.json"),
        r#"{"schema":1,"checks":[{"id":"value","anchor":"m","csv":"measurements.csv","row":1,"column":1}]}"#,
    )?;
    fs::write(p.root.join("measurements.csv"), vec![b'1'; (1 << 20) + 1])?;
    let result = p.cli(None, 0)?;
    assert_eq!(result["findings"][0]["reason"], "csv_invalid");
    assert_eq!(result["coverage"]["evidence"], "unverifiable");
    Ok(())
}

#[test]
fn reader_rechecks_profile_and_rejects_saved_path_substitution() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let main = root.join("main.typ");
    fs::write(&main, "= Text\nBody")?;
    let rules = root.join("limits.json");
    fs::write(&rules, r#"{"schema":1,"maxCharacters":10}"#)?;
    let mut report = paper::check(
        root,
        &main,
        &json!({"profile":"limits.json","strict":true}),
        &Default::default(),
        None,
    )?;
    let saved = root.join("report.json");
    let open = || {
        reader::inspect(
            root,
            &main,
            &Value::Null,
            &Default::default(),
            || panic!("no compile"),
            Some(saved.clone()),
        )
    };
    fs::write(&saved, serde_json::to_vec(&report)?)?;
    assert_eq!(open()?, report);
    fs::write(&rules, r#"{"schema":1,"maxCharacters":11}"#)?;
    assert!(open().is_err());
    report["conditions"]["profile"]["path"] = json!("../limits.json");
    fs::write(&saved, serde_json::to_vec(&report)?)?;
    assert!(open().is_err());
    Ok(())
}

#[test]
#[ignore = "requires VEZ_TEST_TINYMIST"]
fn pdf_standards_survive_replay_without_authorizing_arbitrary_flags() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let main = root.join("standard.typ");
    fs::write(&main, "= Introduction\n\nResults")?;
    let exe = PathBuf::from(std::env::var_os("VEZ_TEST_TINYMIST").unwrap());
    let options = json!({"system":false,"pdfStandard":"a-2b"});
    let report = paper::check(root, &main, &options, &BTreeMap::new(), Some(&exe))?;
    assert_eq!(report["success"], true, "{report}");
    assert_eq!(report["conditions"]["pdfStandard"], "a-2b");
    let saved = root.join("saved.json");
    fs::write(&saved, report.to_string())?;
    let inspect = || {
        reader::inspect(
            root,
            &main,
            &json!({"system":false}),
            &BTreeMap::new(),
            || Ok(exe.clone()),
            Some(saved.clone()),
        )
    };
    assert_eq!(inspect()?, report);
    let mut forged = report.clone();
    forged["conditions"]["pdfStandard"] = json!("--package-path");
    fs::write(&saved, forged.to_string())?;
    assert!(inspect().unwrap_err().to_string().contains("standard"));
    Ok(())
}
