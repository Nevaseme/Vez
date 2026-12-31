// SPDX-License-Identifier: GPL-3.0-or-later
//! Keep help, agent discovery and the two manuals on one contract. Read the
//! embedded catalog only on demand. Discovery starts no child processes.
use serde_json::{Value, json};
use vez_core::companion;

fn catalog() -> Value {
    serde_json::from_str(include_str!("commands.json")).expect("invalid bundled command catalog")
}

pub fn capabilities() -> Value {
    let mut data = catalog();
    let desktop = companion::can_open();
    let pdf = companion::has_pdf();
    let compiler = companion::compiler_path().is_ok_and(|p| p.is_file());
    data["companions"] = json!({"desktop":desktop,"pdf":pdf,"tinymist":compiler});
    data["schema"] = json!(1);
    data["version"] = json!(env!("CARGO_PKG_VERSION"));
    data["rules"] = json!(vez_core::RULES);
    data["exitCodes"] =
        json!({"0":"completed","1":"findings","2":"usage_or_execution_error","3":"incomplete"});
    data["command"] = json!("capabilities");
    data["ok"] = json!(true);
    data["diagnostics"] = json!([]);
    data["coordinates"] = json!({"source":"one-based Unicode scalar lines and columns",
         "pdf":"one-based page, [left, top, right, bottom] in points from top left"});
    data["layoutAvailable"] = json!(pdf);
    data["evidence"] = json!({"manifestSchemas":[1,2],"pdfQuoteAvailable":pdf,
        "quoteMatching":"page text layer","claimMatching":"unique static passage with one selected quantity or a qualitative PDF quote",
        "validation":"author review required"});
    data["referenceVerification"] = json!({"online":"refs --verify","offline":"refs --verify --offline-cache",
        "services":["Crossref","OpenAlex","PubMed","arXiv"],"requires":"system curl for online requests"});
    data["fix"] = json!({"codes":vez_core::fix_command::CODES,"default":"dry-run","scope":"one bibliography"});
    data["networkByDefault"] = json!(false);
    data
}

pub fn help(command: Option<&str>) {
    let data = catalog();
    println!("vez COMMAND [OPTIONS]\n");
    for (name, entry) in data["commands"].as_object().unwrap() {
        if command.is_some_and(|cmd| data["commands"].get(cmd).is_some() && cmd != name) {
            continue;
        }
        let flags = entry["flags"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" ");
        println!(
            "  vez {name} {} [{flags}]\n    {}",
            entry["argument"].as_str().unwrap(),
            entry["help"].as_str().unwrap()
        );
    }
    println!();
    for (flag, opt) in data["options"].as_object().unwrap() {
        if let Some(cmd) = command
            && let Some(flags) = data["commands"][cmd]["flags"].as_array()
            && !flags.iter().any(|v| v == flag.as_str())
            && !matches!(flag.as_str(), "--help" | "--")
        {
            continue;
        }
        let alias = opt["alias"]
            .as_str()
            .map(|a| format!("{a}, "))
            .unwrap_or_default();
        let arg = opt["value"].as_str().unwrap_or("");
        println!(
            "  {:30} {}",
            format!("{alias}{flag} {arg}"),
            opt["help"].as_str().unwrap()
        );
    }
    println!("\nUse vez capabilities --json to inspect the installed tools.");
    println!("Exit 0 completed, 1 findings, 2 usage or execution error, 3 incomplete coverage.");
}

#[test]
fn help_flags_are_known_and_unique() {
    let data = catalog();
    for (_, entry) in data["commands"].as_object().unwrap() {
        let mut seen = std::collections::BTreeSet::new();
        for flag in entry["flags"].as_array().unwrap() {
            let flag = flag.as_str().unwrap();
            assert!(seen.insert(flag));
            assert!(data["options"][flag]["help"].is_string());
        }
    }
}
