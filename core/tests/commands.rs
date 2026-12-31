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
        "check", "compile", "inspect", "render", "refs", "evidence", "stats", "outline", "open",
        "preview",
    ] {
        let r = cli(temp.path(), &[cmd, "--unknown", "--json"], 2);
        assert_eq!(r["ok"], false);
        assert!(r["error"].is_string());
    }
    Ok(())
}
