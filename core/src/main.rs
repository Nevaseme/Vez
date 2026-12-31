// SPDX-License-Identifier: GPL-3.0-or-later
//! Only open and preview start the editor.
mod extended;
mod source_commands;
use anyhow::{Context as _, Result, bail, ensure};
use serde_json::{Value, json};
use std::{env, path::PathBuf, process::ExitCode};
use vez_core::companion;

mod catalog;
const USAGE: &str = "Use vez --help to list commands.";

#[derive(Default)]
struct Request {
    main: PathBuf,
    root: Option<PathBuf>,
    exe: Option<PathBuf>,
    output: Option<PathBuf>,
    previous: Option<PathBuf>,
    source_only: bool,
    json: bool,
    options: Value,
}

fn parse(args: &[String]) -> Result<Request> {
    let mut iter = args.iter().map(String::as_str);
    let command = iter.next().context(USAGE)?;
    ensure!(matches!(command, "check" | "compile"), "{USAGE}");
    let mut req = Request {
        options: json!({"inputs":{},"fonts":[]}),
        ..Default::default()
    };
    let mut positional = false;
    while let Some(arg) = iter.next() {
        let mut value = || {
            iter.next()
                .filter(|s| !s.is_empty() && !s.starts_with("--"))
                .with_context(|| format!("Missing value after {arg}"))
        };
        match if positional { "" } else { arg } {
            "--" => positional = true,
            "--json" => req.json = true,
            "--compare" if command == "check" && req.previous.is_none() => {
                req.previous = Some(value()?.into())
            }
            "--source-only" if command == "check" && !req.source_only => req.source_only = true,
            "--profile" if command == "check" && req.options["profile"].is_null() => {
                req.options["profile"] = json!(value()?)
            }
            "--checks" if command == "check" && req.options["checks"].is_null() => {
                req.options["checks"] = json!(value()?)
            }
            "--strict" if command == "check" && req.options["strict"].is_null() => {
                req.options["strict"] = json!(true)
            }
            "--render-issues" if command == "check" && req.options["renderIssues"].is_null() => {
                req.options["renderIssues"] = json!(value()?);
            }
            "--layout" if command == "check" && req.options["layout"].is_null() => {
                req.options["layout"] = true.into()
            }
            "--pdf-standard" if req.options["pdfStandard"].is_null() => {
                req.options["pdfStandard"] = json!(value()?);
            }
            "--ignore-system-fonts" => req.options["system"] = false.into(),
            "--tinymist" if req.exe.is_none() => req.exe = Some(value()?.into()),
            "--root" if req.root.is_none() => req.root = Some(value()?.into()),
            "-o" | "--output" if command == "compile" && req.output.is_none() => {
                req.output = Some(value()?.into())
            }
            "--package-path" if req.options["packagePath"].is_null() => {
                req.options["packagePath"] = value()?.into()
            }
            "--package-cache-path" if req.options["packageCachePath"].is_null() => {
                req.options["packageCachePath"] = value()?.into()
            }
            "--font-path" => req.options["fonts"]
                .as_array_mut()
                .unwrap()
                .push(value()?.into()),
            "--input" => {
                let (k, v) = value()?.split_once('=').context("Expected NAME=VALUE")?;
                ensure!(
                    !k.is_empty() && req.options["inputs"][k].is_null(),
                    "Invalid or duplicate input name"
                );
                req.options["inputs"][k] = v.into();
            }
            flag if flag.starts_with('-') => bail!("Unknown or repeated option: {flag}"),
            _ if req.main.as_os_str().is_empty() => req.main = arg.into(),
            _ => bail!("Expected one main .typ file"),
        }
    }
    ensure!(
        !req.main.as_os_str().is_empty(),
        "Expected a main .typ file"
    );
    ensure!(
        !req.source_only || req.exe.is_none(),
        "--source-only excludes --tinymist"
    );
    if command == "compile" && req.output.is_none() {
        req.output = Some(req.main.with_extension("pdf"));
    }
    ensure!(
        !req.source_only || req.options["layout"] != true,
        "--layout requires compilation"
    );
    ensure!(
        req.options["renderIssues"].is_null() || req.options["layout"] == true,
        "--render-issues requires --layout"
    );
    ensure!(
        !req.source_only || req.options["pdfStandard"].is_null(),
        "--pdf-standard requires compilation"
    );
    Ok(req)
}

fn run(req: Request) -> Result<(Value, bool)> {
    let main = req
        .main
        .canonicalize()
        .context("Cannot open the main file")?;
    let root = match req.root {
        Some(path) => path
            .canonicalize()
            .context("Cannot open the project root")?,
        None => main.parent().context("Missing project root")?.to_owned(),
    };
    let exe = if req.source_only {
        None
    } else {
        let file = match req.exe {
            Some(path) => path,
            None => companion::compiler_path()?,
        };
        Some(
            file.canonicalize()
                .context("Install Tinymist beside vez or specify --tinymist FILE")?,
        )
    };
    let mut result = match &req.output {
        Some(output) => vez_core::export(
            &root,
            &main,
            &req.options,
            exe.as_deref().unwrap(),
            &std::path::absolute(output)?,
        )?,
        None => vez_core::check(
            &root,
            &main,
            &req.options,
            &Default::default(),
            exe.as_deref(),
        )?,
    };
    if let Some(output) = req.output
        && result["ok"] == true
    {
        result["result"] =
            json!({"output":source_commands::filename(&std::path::absolute(output)?)?});
    }
    if let Some(path) = req.previous {
        use std::io::Read as _;
        ensure!(path.is_file(), "Expected an earlier report file");
        let mut data = Vec::new();
        std::fs::File::open(path)?
            .take((16 << 20) + 1)
            .read_to_end(&mut data)?;
        ensure!(data.len() <= 16 << 20, "Report exceeds 16 MiB");
        let previous: Value =
            serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))?;
        result["comparison"] = vez_core::compare(&previous, &result)?;
        result["diagnosticDiff"] = vez_core::diagnostic_diff(&previous, &result)?;
    }
    Ok((result, req.json))
}

fn display(report: &Value) {
    println!(
        "{}  [{}]  compile={}",
        report["main"].as_str().unwrap(),
        report["revision"].as_str().unwrap(),
        report["coverage"]["compile"].as_str().unwrap()
    );
    if let Some(pages) = report["pages"].as_u64() {
        println!("Pages: {pages}");
    }
    for finding in report["findings"].as_array().into_iter().flatten() {
        println!(
            "{}  {}  {}  {} → {}  {}",
            finding["id"],
            finding["state"],
            finding["reason"],
            finding["observed"],
            finding["expected"],
            finding["evidence"]
        );
    }
    for diff in report["comparison"].as_array().into_iter().flatten() {
        println!(
            "{}  {}  {} → {}",
            diff["id"], diff["change"], diff["before"], diff["after"]
        );
    }
    let diff = &report["diagnosticDiff"];
    if diff.is_object() {
        if diff["comparable"] == true {
            println!(
                "Diagnostics +{} -{}  continuing {}",
                diff["added"], diff["removed"], diff["continuing"]
            );
        } else {
            println!("Diagnostic checks or coverage differ.");
        }
    }
    for group in ["headings", "citations", "unresolved", "diagnostics"] {
        for row in report[group].as_array().unwrap() {
            println!(
                "{}:{}:{}  {}  {}",
                row["page"]
                    .as_u64()
                    .map(|n| format!("PDF page {n}"))
                    .unwrap_or_else(|| row["path"].as_str().unwrap_or("-").to_owned()),
                row["line"].as_u64().unwrap_or(0),
                row["column"].as_u64().unwrap_or(0),
                row["severity"].as_str().unwrap_or(group),
                row["message"]
                    .as_str()
                    .or_else(|| row["value"].as_str())
                    .unwrap_or("-")
            );
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    if args
        .iter()
        .take_while(|s| s.as_str() != "--")
        .any(|s| matches!(s.as_str(), "-h" | "--help"))
    {
        catalog::help(args.first().map(String::as_str));
        return ExitCode::SUCCESS;
    }
    if args == ["--version"] || args == ["-V"] {
        #[cfg(windows)]
        if let Ok(version) = env::var("VEZ_MANAGED_VERSION")
            && version.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        {
            println!("Vez {version}");
            return ExitCode::SUCCESS;
        }
        println!("vez-core {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if args == ["capabilities"] || args == ["capabilities", "--json"] {
        let value = catalog::capabilities();
        if args.len() == 2 {
            println!("{value}");
        } else {
            println!("{value:#}");
        }
        return ExitCode::SUCCESS;
    }
    match extended::dispatch(&args) {
        Ok((report, json)) => {
            if json {
                println!("{report}")
            } else if report["command"] == "stats" || report["rules"].is_null() {
                extended::display(&report)
            } else {
                display(&report)
            }
            ExitCode::from(vez_core::status(&report))
        }
        Err(err) => {
            if args.iter().any(|s| s == "--json") {
                println!(
                    "{}",
                    json!({"schema":1,"error":format!("{err:#}"),"ok":false,"command":args.first(),"result":null,"diagnostics":[{"severity":"error","message":format!("{err:#}")}]})
                );
            } else {
                eprintln!("{err:#}");
            }
            ExitCode::from(2)
        }
    }
}
