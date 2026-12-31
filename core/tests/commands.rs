// SPDX-License-Identifier: GPL-3.0-or-later
//! Test the independent CLI with no reachable editor or external tools.
use anyhow::Result;
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn cli(work: &Path, args: &[&str], status: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_vez"))
        .current_dir(work)
        .env("PATH", "")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(status), "{args:?}: {output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn commands_never_discover_tools_from_the_manuscript_directory() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let work = folder.path();
    fs::write(
        work.join("main.typ"),
        "= Intro\n#include \"章 1.typ\"\n#bibliography(\"refs.bib\")",
    )?;
    fs::write(work.join("章 1.typ"), "== 結果\n#cite(label(\"a/b\"))")?;
    fs::write(
        work.join("refs.bib"),
        "@book{a/b,title={Study}}\n@book{unused,title={Unused}}\n",
    )?;
    let outline = cli(work, &["outline", "--json", "--", "main.typ"], 0);
    let headings = outline["result"]["headings"].as_array().unwrap();
    assert_eq!(headings.len(), 2);
    assert_eq!(headings[1]["level"], 2);
    assert_eq!(headings[1]["title"], "結果");
    let refs = cli(
        work,
        &[
            "refs", "main.typ", "--unused", "--bib", "refs.bib", "--json",
        ],
        0,
    );
    let entries = refs["result"]["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["key"], "unused");
    fs::write(work.join("ignored.pdf"), "%PDF-fake")?;
    for name in ["cli", "zed", "vez-pdf", "tinymist"] {
        fs::write(
            work.join(name)
                .with_extension(std::env::consts::EXE_EXTENSION),
            "unused",
        )?;
    }
    for cmd in ["open", "preview", "stats", "inspect", "render"] {
        let arg = if matches!(cmd, "inspect" | "render") {
            "ignored.pdf"
        } else {
            "main.typ"
        };
        let result = cli(work, &[cmd, arg, "--json"], 2);
        assert_eq!(result["ok"], false);
        assert_eq!(result["command"], cmd);
    }
    assert!(!work.join("main.pdf").exists());
    Ok(())
}

#[test]
fn invalid_options_return_a_json_error() -> Result<()> {
    let temp = tempfile::tempdir()?;
    for cmd in [
        "check", "compile", "inspect", "render", "fix", "refs", "evidence", "stats", "outline",
        "open", "preview",
    ] {
        let r = cli(temp.path(), &[cmd, "--unknown", "--json"], 2);
        assert_eq!(r["ok"], false);
        assert!(r["error"].is_string());
    }
    Ok(())
}

#[test]
fn fix_reviews_a_single_literal_field_then_preserves_every_other_byte() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let paper = "The claim is 3.14. #bibliography(\"refs.bib\")";
    fs::write(root.join("main.typ"), paper)?;
    let path = root.join("refs.bib");
    let before = "\u{feff}% 日本語\r\n@article(key,\r\n  title={3.14}, doi={https://doi.org/10.1234/AbC},\r\n  url=\"http://dx.doi.org/10.1234/AbC\")";
    fs::write(&path, before)?;
    let preview = cli(root, &["fix", "main.typ", "--json"], 0);
    let result = &preview["result"];
    assert_eq!(result["edits"].as_array().unwrap().len(), 2);
    assert_eq!(result["applied"], false);
    assert!(result["diff"].as_str().unwrap().contains("@@ -1,4 +1,4 @@"));
    assert!(
        result["diff"]
            .as_str()
            .unwrap()
            .contains("\\ No newline at end of file")
    );
    assert_eq!(fs::read_to_string(&path)?, before);
    let sha = result["sha256"].as_str().unwrap();
    fs::write(&path, format!("{before}\n"))?;
    cli(
        root,
        &[
            "fix",
            "main.typ",
            "--apply",
            "--expect-sha256",
            sha,
            "--json",
        ],
        2,
    );
    assert_eq!(fs::read_to_string(&path)?, format!("{before}\n"));
    fs::write(&path, before)?;
    let applied = cli(
        root,
        &[
            "fix",
            "main.typ",
            "--bib",
            "refs.bib",
            "--apply",
            "--only",
            "VEZ_DOI_URL",
            "--expect-sha256",
            sha,
            "--json",
        ],
        0,
    );
    assert_eq!(applied["result"]["applied"], true);
    assert_eq!(
        fs::read_to_string(&path)?,
        before.replace("https://doi.org/", "")
    );
    let final_run = cli(root, &["fix", "main.typ", "--apply", "--json"], 0);
    assert_eq!(final_run["result"]["afterSha256"], result["afterSha256"]);
    assert_eq!(
        fs::read_to_string(&path)?,
        before
            .replace("https://doi.org/", "")
            .replace("http://dx.doi.org/", "https://doi.org/")
    );
    let noop = cli(root, &["fix", "main.typ", "--dry-run", "--json"], 0);
    assert_eq!(noop["result"]["diff"], "");
    assert_eq!(fs::read_to_string(root.join("main.typ"))?, paper);
    Ok(())
}

#[test]
fn yaml_literal_edits_and_offline_verification_are_explicit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::write(root.join("main.typ"), [0xff, 0xff])?;
    let yaml = root.join("books.yaml");
    let before = "ref:\n  type: Article\n  title: 'A study'\n  serial-number:\n    doi: 'http://doi.org/10.2222/safe'\n";
    fs::write(&yaml, before)?;
    let report = cli(
        root,
        &[
            "refs",
            "main.typ",
            "--bib",
            "books.yaml",
            "--verify",
            "--offline-cache",
            "--json",
        ],
        0,
    );
    assert_eq!(report["result"]["entries"][0]["reason"], "cache_miss");
    assert!(!root.join(".vez").exists());
    for args in [
        vec!["fix", "main.typ", "--only", "VEZ_UNIT", "--json"],
        vec!["fix", "main.typ", "--apply", "--dry-run", "--json"],
        vec!["refs", "main.typ", "--retractions", "--json"],
        vec!["refs", "main.typ", "--verify", "--context", "--json"],
        vec![
            "refs", "main.typ", "--verify", "--bib", "main.typ", "--json",
        ],
    ] {
        cli(root, &args, 2);
    }
    assert_eq!(fs::read_to_string(&yaml)?, before);
    let report = cli(root, &["fix", "main.typ", "--apply", "--json"], 0);
    assert_eq!(report["result"]["applied"], true);
    assert_eq!(
        fs::read_to_string(&yaml)?,
        before.replace("http://doi.org/", "")
    );
    Ok(())
}
