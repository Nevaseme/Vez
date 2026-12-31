// SPDX-License-Identifier: GPL-3.0-or-later
//! Share the manuscript reader and the isolated PDF worker with Zed.
use super::{companion, parse, run, source_commands};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn report(command: &str, file: &Path, mut result: Value) -> Value {
    let mut warnings = Vec::new();
    if let Some(layout) = result.as_object_mut().and_then(|o| o.remove("issues")) {
        for issue in layout.as_array().into_iter().flatten() {
            warnings
                .push(json!({"severity":"warning","file":file,"page":issue[0],"message":issue[1]}));
        }
    }
    json!({"schema":1, "command":command,"ok":true,"file":file,"result":result,"diagnostics":warnings})
}

fn rendered(args: &[String], command: &str) -> Result<(Value, bool)> {
    let mut options = args.to_owned();
    options[0] = "check".into();
    let mut req = parse(&options)?;
    ensure!(
        !req.source_only && req.previous.is_none() && req.options["layout"] != true,
        "This operation requires a full check without --compare"
    );
    let main = std::path::absolute(&req.main)?;
    // Never publish a PDF or read an earlier one for stats or layout.
    let dir = tempfile::tempdir()?;
    let pdf = dir.path().join("checked.pdf");
    req.output = Some(pdf.clone());
    let (mut data, json) = run(req)?;
    let ok = vez_core::status(&data) == 0;
    let result = if ok {
        companion::pdf(&pdf, "stats")?
    } else {
        Value::Null
    };
    let mut extra = report(command, &main, result);
    extra["ok"] = json!(ok);
    for key in ["command", "ok", "result", "file"] {
        data[key] = extra[key].take();
    }
    data["diagnostics"]
        .as_array_mut()
        .unwrap()
        .append(extra["diagnostics"].as_array_mut().unwrap());
    Ok((data, json))
}

pub fn dispatch(args: &[String]) -> Result<(Value, bool)> {
    let cmd = args.first().context(super::USAGE)?.as_str();
    if cmd == "stats" {
        return rendered(args, cmd);
    }
    if !matches!(cmd, "open" | "preview" | "refs" | "outline" | "inspect") {
        return run(parse(args)?);
    }
    let (mut json, mut unused, mut layout, mut positional) = (false, false, false, false);
    let (mut context, mut duplicates) = (false, false);
    let mut file = None;
    let mut root = None;
    let mut bib = Vec::new();
    let mut iter = args[1..].iter();
    while let Some(arg) = iter.next() {
        let mut value = || -> Result<PathBuf> {
            let path = iter
                .next()
                .filter(|p| !p.is_empty() && !p.starts_with("--"))
                .context("Missing file or directory")?;
            Ok(Path::new(path).canonicalize()?)
        };
        match if positional { "" } else { arg.as_str() } {
            "--" => positional = true,
            "--json" if !json => json = true,
            "--root" if matches!(cmd, "refs" | "outline") && root.is_none() => {
                root = Some(value()?)
            }
            "--bib" if cmd == "refs" => bib.push(value()?),
            "--unused" if cmd == "refs" && !unused => unused = true,
            "--context" if cmd == "refs" && !context => context = true,
            "--duplicates" if cmd == "refs" && !duplicates => duplicates = true,
            "--layout" if cmd == "inspect" && !layout => layout = true,
            flag if flag.starts_with('-') => bail!("Invalid or repeated option for {cmd}: {flag}"),
            _ if file.is_none() && !arg.is_empty() => file = Some(Path::new(arg).canonicalize()?),
            _ => bail!("Expected exactly one path"),
        }
    }
    let file = file.context("Missing path")?;
    let result = match cmd {
        "open" | "preview" => companion::open(
            Path::new(&source_commands::filename(&file)?),
            cmd == "preview",
        )?,
        "inspect" => companion::pdf(&file, if layout { "layout" } else { "inspect" })?,
        "refs" => vez_core::references(
            root.as_deref()
                .or(file.parent())
                .context("Missing project root")?,
            &file,
            &bib,
            vez_core::ReferenceOptions {
                unused,
                context,
                duplicates,
            },
        )?,
        _ => source_commands::run(
            cmd,
            root.as_deref()
                .or(file.parent())
                .context("Missing project root")?,
            &file,
            &bib,
            unused,
        )?,
    };
    Ok((
        report(cmd, Path::new(&source_commands::filename(&file)?), result),
        json,
    ))
}

pub fn display(data: &Value) {
    let result = &data["result"];
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    if let Some(pages) = result["pages"].as_u64() {
        println!("Pages: {pages}");
        if let Some(count) = result["characters"].as_u64() {
            println!("Characters: {count}  Words: {}", result["words"]);
        }
    }
    for item in result["headings"].as_array().into_iter().flatten() {
        println!(
            "{}:{} {} {}",
            text(&item["file"]),
            item["line"],
            "=".repeat(item["level"].as_u64().unwrap_or(1) as usize),
            text(&item["title"])
        );
    }
    for item in result["entries"].as_array().into_iter().flatten() {
        let status = match item["used"].as_bool() {
            Some(true) => "used",
            Some(false) => "unused",
            None => "unknown",
        };
        println!("{status} {}  {}", text(&item["key"]), text(&item["title"]));
        for site in item["citations"].as_array().into_iter().flatten() {
            println!(
                "  {}:{}:{}  {}",
                text(&site["path"]),
                site["line"],
                site["column"],
                text(&site["context"]["sentence"])
            );
        }
    }
    for group in result["duplicates"].as_array().into_iter().flatten() {
        let names = group["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| text(&e["value"]))
            .collect::<Vec<_>>();
        println!("{}  {}", text(&group["match"]), names.join(", "));
    }
    for item in result["bookmarks"].as_array().into_iter().flatten() {
        println!("{} {}", item["page"], text(&item["title"]));
    }
    if result["requested"].is_string() {
        println!("{}", text(&data["file"]));
    }
    for row in data["diagnostics"].as_array().into_iter().flatten() {
        eprintln!(
            "{} {} {}",
            text(&row["severity"]),
            row["page"]
                .as_u64()
                .map(|page| format!("(page {page})"))
                .unwrap_or_default(),
            text(&row["message"])
        );
    }
}
