// SPDX-License-Identifier: GPL-3.0-or-later
//! Only author-declared local evidence is inspected.
use super::{
    paper_evidence,
    paper_project::{self, Buffers, Project, digest, name},
    preview_root,
};
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
pub fn manifest(root: &Path, main: &str) -> PathBuf {
    root.join(main).with_extension("vez.json")
}
fn read(root: &Path, path: &Path, dirty: &Buffers, limit: usize) -> Result<Vec<u8>> {
    if let Some(s) = dirty.get(path) {
        ensure!(s.len() <= limit, "Evidence too large");
        return Ok(s.as_bytes().to_vec());
    }
    ensure!(
        preview_root::plain(root, path) && path.is_file(),
        "Expected local evidence"
    );
    paper_project::read_file(path, limit)
}
fn utf8(bytes: &[u8]) -> Result<&str> {
    Ok(std::str::from_utf8(
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes),
    )?)
}
pub fn inspect(
    root: &Path,
    main: &str,
    dirty: &Buffers,
    project: &mut Project,
) -> Result<Vec<Value>> {
    let file = manifest(root, main);
    if !dirty.contains_key(&file) && !file.try_exists()? {
        return Ok(vec![]);
    }
    let data = read(root, &file, dirty, 256 << 10)?;
    let config: Value = serde_json::from_str(utf8(&data)?).context("Invalid .vez.json")?;
    ensure!(config["schema"] == 1, "Unsupported evidence manifest");
    let checks = config["checks"]
        .as_array()
        .context("Expected a checks array")?;
    ensure!(checks.len() <= 128, "Too many evidence links");
    project.files.insert(
        name(root, &file)?,
        json!({"kind":"manifest","sha256":digest(&data),"dirty":dirty.contains_key(&file)}),
    );
    let mut sources = BTreeMap::new();
    let mut evidence = BTreeMap::new();

    for check in checks {
        let anchor = check["anchor"].as_str().context("Missing Typst label")?;
        for label in project.labels.iter().filter(|l| l["value"] == anchor) {
            let key = label["path"].as_str().context("Missing label path")?;
            if !sources.contains_key(key) {
                let bytes = read(root, &root.join(key), dirty, 32 << 20)?;
                ensure!(
                    project.files[key]["sha256"] == digest(&bytes),
                    "Source changed while checking evidence"
                );
                sources.insert(key.to_owned(), utf8(&bytes)?.to_owned());
            }
        }
        let kind = match (check.get("pdf"), check.get("csv")) {
            (Some(_), None) => "pdf",
            (None, Some(_)) => "csv",
            _ => anyhow::bail!("Expected one PDF or CSV per check"),
        };
        let key = check[kind].as_str().context("Missing evidence path")?;
        let path = root.join(key);
        ensure!(
            key == name(root, &path)?
                && path
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case(kind)),
            "Use a project-relative PDF or CSV path"
        );
        evidence.insert(key, kind);
    }
    let mut remaining = 512 << 20;
    let mut csv_budget: usize = 16 << 20;
    for (key, kind) in evidence {
        let path = root.join(key);
        let edited = dirty.contains_key(&path);
        if !edited && !path.try_exists()? {
            project.files.insert(
                key.into(),
                json!({"kind":"missing","dirty":false,"sha256":null}),
            );
            continue;
        }
        ensure!(
            preview_root::plain(root, &path) && path.is_file(),
            "Expected a project file: {key}"
        );
        let mut valid_pdf = false;

        let csv_too_large = kind == "csv"
            && match dirty.get(&path) {
                Some(text) => text.len() > 1 << 20,
                None => path.metadata()?.len() > 1 << 20,
            };
        let sha = if csv_too_large {
            // Still watch the input for changes. Do not lose unrelated
            // findings because one table exceeds the parser's limit.
            if let Some(text) = dirty.get(&path) {
                digest(text.as_bytes())
            } else {
                paper_project::transfer(File::open(&path)?, std::io::sink(), &mut remaining)?
            }
        } else if kind == "pdf" {
            ensure!(!edited, "Save the PDF before checking it");
            let mut magic = [0; 5];
            valid_pdf = File::open(&path)?.read_exact(&mut magic).is_ok() && &magic == b"%PDF-";
            match project.files.get(key).and_then(|x| x["sha256"].as_str()) {
                Some(hash) => hash.to_owned(),
                None => {
                    paper_project::transfer(File::open(&path)?, std::io::sink(), &mut remaining)?
                }
            }
        } else {
            let bytes = read(root, &path, dirty, 1 << 20)?;
            csv_budget = csv_budget
                .checked_sub(bytes.len())
                .context("CSV inputs exceed 16 MiB")?;
            if let Ok(text) = utf8(&bytes) {
                sources.insert(key.to_owned(), text.to_owned());
            }
            digest(&bytes)
        };
        if let Some(existing) = project.files.get(key) {
            ensure!(
                existing["sha256"] == sha,
                "Evidence changed during inspection"
            );
        }
        let mut entry = json!({"kind":kind,"dirty":edited,"sha256":sha});
        if kind == "pdf" {
            entry["validPdf"] = json!(valid_pdf);
        }
        project.files.insert(key.into(), entry);
    }
    paper_evidence::evaluate(
        checks,
        &sources,
        &project.files,
        &project.labels,
        &project.citations,
    )
}
