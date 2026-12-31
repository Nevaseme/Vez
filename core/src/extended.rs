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
        !req.source_only
            && req.previous.is_none()
            && req.options["layout"] != true
            && req.options["pdfStandard"].is_null()
            && req.options["checks"].is_null()
            && req.options["strict"].is_null()
            && req.options["profile"].is_null(),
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

fn page_numbers(spec: &str) -> Result<Vec<u32>> {
    let mut pages = Vec::new();
    for range in spec.split(',') {
        let (a, b) = range.split_once('-').unwrap_or((range, range));
        let first = a.parse::<u32>()?;
        let last = b.parse::<u32>()?;
        ensure!(
            first > 0 && first <= last && (last - first) < 32,
            "Invalid page range"
        );
        for n in first..=last {
            ensure!(
                pages.len() < 32 && !pages.contains(&n),
                "Choose up to 32 distinct pages"
            );
            pages.push(n);
        }
    }
    Ok(pages)
}

fn render(args: &[String]) -> Result<(Value, bool)> {
    let mut options = std::collections::BTreeMap::new();
    let (mut positional, mut json, mut file) = (false, false, None);
    let mut iter = args[1..].iter().map(String::as_str);
    while let Some(arg) = iter.next() {
        match if positional { "" } else { arg } {
            "--" => positional = true,
            "--json" if !json => json = true,
            flag @ ("--pages" | "--dpi" | "--crop" | "-o" | "--output") => {
                let key = if flag == "-o" { "--output" } else { flag };
                let value = iter
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .context("Missing render option value")?;
                ensure!(
                    options.insert(key, value).is_none(),
                    "Repeated option: {key}"
                );
            }
            flag if flag.starts_with('-') => bail!("Invalid or repeated option: {flag}"),
            _ if file.is_none() && !arg.is_empty() => file = Some(Path::new(arg).canonicalize()?),
            _ => bail!("Expected one PDF file"),
        }
    }
    let file = file.context("Missing PDF path")?;
    let output = Path::new(options.get("--output").copied().unwrap_or("."));
    let file_output = output
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        && !output.is_dir();
    let dpi = options
        .get("--dpi")
        .copied()
        .unwrap_or("144")
        .parse::<u32>()?;
    ensure!((72..=300).contains(&dpi), "Expected 72 to 300 dpi");
    let pages = page_numbers(options.get("--pages").copied().unwrap_or("1"))?;
    let crop = options
        .get("--crop")
        .map(|v| -> Result<_> {
            let coords = v
                .split(',')
                .map(str::parse::<f64>)
                .collect::<Result<Vec<_>, _>>()?;
            ensure!(
                coords.len() == 4
                    && coords.iter().all(|n| n.is_finite() && *n >= 0.)
                    && coords[0] < coords[2]
                    && coords[1] < coords[3],
                "Expected --crop left,top,right,bottom"
            );
            Ok(coords)
        })
        .transpose()?;
    let result = companion::render(
        &file,
        json!({"pages":pages,"dpi":dpi,"crop":crop}),
        output,
        file_output,
        options.contains_key("--output"),
        |_| Ok(()),
    )?;
    Ok((
        report(
            "render",
            Path::new(&source_commands::filename(&file)?),
            result,
        ),
        json,
    ))
}

pub fn dispatch(args: &[String]) -> Result<(Value, bool)> {
    let cmd = args.first().context(super::USAGE)?.as_str();
    if cmd == "fix" {
        let (file, result, json) = vez_core::fix_command::dispatch(&args[1..])?;
        return Ok((
            report(cmd, Path::new(&source_commands::filename(&file)?), result),
            json,
        ));
    }
    if cmd == "render" {
        return render(args);
    }
    if cmd == "stats" {
        return rendered(args, cmd);
    }
    if !matches!(
        cmd,
        "open" | "preview" | "refs" | "outline" | "inspect" | "evidence"
    ) {
        return run(parse(args)?);
    }
    let (mut json, mut unused, mut layout, mut positional) = (false, false, false, false);
    let (mut context, mut duplicates) = (false, false);
    let mut file = None;
    let mut root = None;
    let mut bib = Vec::new();
    let mut verify = false;
    let mut options = vez_core::bib_verify::Options::default();
    let mut evidence = std::collections::BTreeMap::new();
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
            flag @ ("--key" | "--query" | "--pdf") if cmd == "evidence" => {
                let raw = iter
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .context("Missing evidence option value.")?;
                ensure!(
                    evidence.insert(flag, raw.as_str()).is_none(),
                    "Repeated evidence option."
                );
            }
            "--root" if matches!(cmd, "refs" | "outline" | "evidence") && root.is_none() => {
                root = Some(value()?)
            }
            "--verify" if cmd == "refs" && !verify => verify = true,
            "--offline-cache" if cmd == "refs" && !options.offline => options.offline = true,
            "--suggest-fixes" if cmd == "refs" && !options.suggest => options.suggest = true,
            "--retractions" if cmd == "refs" && !options.retractions => options.retractions = true,
            "--bib" if cmd == "refs" => {
                let raw = iter
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .context("Missing bibliography path")?;
                bib.push(std::path::absolute(raw)?);
            }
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
    ensure!(
        verify || !(options.suggest || options.retractions || options.offline),
        "Verification options require refs --verify"
    );
    ensure!(
        !verify || !(unused || duplicates || context),
        "Source filters cannot be combined with --verify"
    );
    if !verify {
        for path in &mut bib {
            *path = path.canonicalize()?;
        }
    }
    let result = match cmd {
        "open" | "preview" => companion::open(
            Path::new(&source_commands::filename(&file)?),
            cmd == "preview",
        )?,
        "inspect" => companion::pdf(&file, if layout { "layout" } else { "inspect" })?,
        "evidence" => vez_core::evidence(
            root.as_deref()
                .or(file.parent())
                .context("Missing project root")?,
            &file,
            evidence
                .get("--key")
                .context("Supply a citation key with --key.")?,
            evidence.get("--query").copied(),
            evidence.get("--pdf").copied(),
        )?,
        "refs" if verify => vez_core::bib_verify::verify(
            root.as_deref()
                .or(file.parent())
                .context("Missing project root")?,
            &file,
            &bib,
            options,
        )?,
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
    for image in result["images"].as_array().into_iter().flatten() {
        println!(
            "{}  {} x {}  {}",
            image["page"],
            image["width"],
            image["height"],
            text(&image["path"])
        );
    }
    if data["command"] == "fix" {
        if let Some(diff) = result["diff"].as_str().filter(|diff| !diff.is_empty()) {
            print!("{diff}");
        } else {
            println!("No safe changes.");
        }
        return;
    }
    if data["command"] == "evidence" {
        println!("{}  {}", text(&result["path"]), text(&result["sha256"]));
        for hit in result["matches"].as_array().into_iter().flatten() {
            println!(
                "{}  {}  {}",
                hit["page"],
                text(&hit["status"]),
                text(&hit["quote"])
            );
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
        if let Some(status) = item["status"].as_str() {
            println!("{status} {}  {}", text(&item["key"]), text(&item["reason"]));
            for suggestion in item["suggestions"].as_array().into_iter().flatten() {
                println!("  {}", suggestion);
            }
            continue;
        }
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
