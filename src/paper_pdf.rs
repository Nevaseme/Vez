// SPDX-License-Identifier: GPL-3.0-or-later
//! The CLI and editor use the same isolated PDFium worker and limits.
use super::compiler;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use smol::{future, process::Command};
use std::{path::Path, time::Duration};

pub(crate) fn run(cmd: &mut Command) -> Result<Vec<u8>> {
    let mut child = cmd.spawn().context("Cannot start the bundled tool")?;
    let stdout = child.stdout.take().context("Missing output")?;
    let stderr = child.stderr.take().context("Missing error stream")?;
    smol::block_on(future::or(
        async {
            let (data, errors) = future::try_zip(
                compiler::read_limited(stdout, 16 << 20),
                compiler::read_limited(stderr, 1 << 20),
            )
            .await?;
            ensure!(
                child.status().await?.success(),
                "The bundled tool failed: {}",
                String::from_utf8_lossy(&errors).trim()
            );
            Ok(data)
        },
        async {
            smol::Timer::after(Duration::from_secs(60)).await;
            bail!("The bundled tool timed out");
        },
    ))
}

pub fn report(path: &Path, mode: &str) -> Result<Value> {
    ensure!(
        path.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf")),
        "Expected a PDF file"
    );
    ensure!(
        matches!(
            mode,
            "layout" | "stats" | "inspect" | "manuscript" | "sizes"
        ),
        "Unknown PDF operation"
    );
    let worker = super::preview_platform::helper("vez-pdf")?;
    ensure!(
        worker.is_file(),
        "This command requires the desktop package with vez-pdf and PDFium"
    );
    let data = run(compiler::command(&worker)
        .arg("pdf-report")
        .arg(path)
        .arg(mode))?;
    let result: Value = serde_json::from_slice(&data)?;
    ensure!(
        result["pages"].as_u64().is_some_and(|pages| pages > 0),
        "Missing page count"
    );
    Ok(result)
}

pub fn layout(pdf: &Path, diagnostics: &mut Vec<Value>) -> Result<Value> {
    let data = report(pdf, "manuscript")?;
    let pages = data["pages"].as_u64().context("Invalid page count")?;
    for issue in data["issues"].as_array().context("Missing layout checks")? {
        let page = issue["page"]
            .as_u64()
            .filter(|n| (1..=pages).contains(n))
            .context("Invalid layout page")?;
        let bounds = issue["bounds"]
            .as_array()
            .context("Invalid layout rectangle")?;
        ensure!(
            bounds.len() == 4
                && bounds.iter().all(Value::is_number)
                && issue["code"].is_string()
                && issue["message"].is_string(),
            "Invalid layout finding"
        );
        diagnostics.push(json!({"severity":"warning","origin":"vez-pdf","page":page,
            "code":issue["code"],"message":issue["message"],"bounds":bounds}));
    }
    Ok(data)
}
