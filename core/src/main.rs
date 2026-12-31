// SPDX-License-Identifier: GPL-3.0-or-later
//! Only open and preview start the editor.
mod extended;
mod source_commands;
use anyhow::{Context as _, Result, bail, ensure};
use serde_json::{Value, json};
use std::{env, path::PathBuf, process::ExitCode};
use vez_core::companion;

const USAGE: &str = "\
vez check MAIN.typ [--source-only] [OPTIONS]
vez compile MAIN.typ -o OUTPUT.pdf [OPTIONS]
vez outline MAIN.typ [--root DIR] [--json]
vez refs MAIN.typ [--root DIR] [--bib FILE] [--unused] [--json]

Desktop package:
vez inspect OUTPUT.pdf [--layout] [--json]
vez check MAIN.typ --layout [OPTIONS]
vez stats MAIN.typ [OPTIONS]
vez open PATH [--json]
vez preview MAIN.typ [--json]

  --root DIR              project root (default: main file's directory)
  --tinymist FILE         compiler (default: next to this executable)
  --input NAME=VALUE      repeat for different sys.inputs keys
  --font-path DIR         repeat for additional font directories
  --ignore-system-fonts   use only explicit and built-in fonts
  --compare FILE          compare checks with a previous JSON report
  --source-only           inspect sources without running a compiler
  --json                  write the versioned report instead of text

Exit 0 completed, 1 findings, 2 usage or execution error, 3 incomplete coverage.";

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
            "--source-only" if command == "check" => req.source_only = true,
            "--ignore-system-fonts" => req.options["system"] = false.into(),
            "--tinymist" if req.exe.is_none() => req.exe = Some(value()?.into()),
            "--root" if req.root.is_none() => req.root = Some(value()?.into()),
            "-o" | "--output" if command == "compile" && req.output.is_none() => {
                req.output = Some(value()?.into())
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
    ensure!(
        command != "compile" || req.output.is_some(),
        "Specify -o OUTPUT.pdf"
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
    let mut result = match req.output {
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
    for group in ["headings", "citations", "unresolved", "diagnostics"] {
        for row in report[group].as_array().unwrap() {
            println!(
                "{}:{}:{}  {}  {}",
                row["path"].as_str().unwrap_or("-"),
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
    if args.iter().any(|s| matches!(s.as_str(), "-h" | "--help")) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args == ["--version"] || args == ["-V"] {
        println!("vez-core {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    match extended::dispatch(&args) {
        Ok((report, json)) => {
            if json {
                println!("{report}")
            } else if report["command"].is_string() {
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
