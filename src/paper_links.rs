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
// Watch both the figure and its source files, including missing inputs. A
// second use as evidence must keep the original snapshot and its file kind.
fn track(
    root: &Path,
    key: &str,
    dirty: &Buffers,
    project: &mut Project,
    remaining: &mut usize,
) -> Result<Option<String>> {
    let path = root.join(key);
    ensure!(
        !key.is_empty() && name(root, &path)? == key,
        "Expected a project-relative research file"
    );
    if let Some(item) = project.files.get(key) {
        return Ok(item["sha256"].as_str().map(str::to_owned));
    }
    ensure!(project.files.len() < 1500, "Too many project files");
    let edit = dirty.get(&path);
    let hash = if let Some(text) = edit {
        *remaining = remaining
            .checked_sub(text.len())
            .context("Research inputs exceed the asset budget")?;
        digest(text.as_bytes())
    } else if !path.try_exists()? {
        project.files.insert(
            key.to_owned(),
            json!({"kind":"missing","dirty":false,"sha256":null}),
        );
        return Ok(None);
    } else {
        ensure!(
            preview_root::plain(root, &path) && path.is_file(),
            "Expected a regular project file"
        );
        paper_project::transfer(File::open(&path)?, std::io::sink(), remaining)?
    };
    project.files.insert(
        key.into(),
        json!({"kind":"asset","dirty":edit.is_some(),"sha256":hash}),
    );
    Ok(Some(hash))
}

fn outputs(
    root: &Path,
    config: &Value,
    dirty: &Buffers,
    project: &mut Project,
    remaining: &mut usize,
) -> Result<()> {
    let Some(entries) = config.get("outputs") else {
        return Ok(());
    };
    let entries = entries
        .as_array()
        .context("Expected a research outputs array")?;
    ensure!(entries.len() <= 512, "Too many research outputs");
    let mut ids = std::collections::BTreeSet::new();
    for entry in entries {
        let id = entry["id"].as_str().context("Missing research output id")?;
        ensure!(
            id.len() <= 128
                && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
                && ids.insert(id),
            "Invalid or duplicate research output id"
        );
        let artifact = entry["artifact"]
            .as_str()
            .context("Missing research artifact")?;
        let sources = entry["sources"]
            .as_object()
            .filter(|s| !s.is_empty())
            .context("Missing research inputs")?;
        let mut stale = track(root, artifact, dirty, project, remaining)?.is_none();
        for (key, value) in sources {
            ensure!(key != artifact, "Artifact cannot be its own input");
            let expected = value
                .as_str()
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .context("Invalid research source SHA-256")?;
            stale |= !track(root, key, dirty, project, remaining)?
                .is_some_and(|sha| sha.eq_ignore_ascii_case(expected));
        }
        if stale {
            project.diagnostics.push(json!({"origin":"vez","code":"VEZ_STALE_RESEARCH_OUTPUT","severity":"warning","id":id,
                "message":format!("Research artifact {id} is missing or its inputs changed. Recalculate the result.")}));
        }
    }
    Ok(())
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
    let data = read(root, &file, dirty, 1 << 20)?;
    let config: Value = serde_json::from_str(utf8(&data)?).context("Invalid .vez.json")?;
    let extended = config["schema"] == 2;
    ensure!(
        extended || config["schema"] == 1,
        "Unsupported evidence manifest"
    );
    ensure!(
        extended || data.len() <= 256 << 10,
        "Schema 1 manifest exceeds 256 KiB."
    );
    let checks = match config.get("checks") {
        Some(value) => value
            .as_array()
            .context("Expected a checks array")?
            .as_slice(),
        None => &[],
    };
    ensure!(
        checks.len() <= if extended { 512 } else { 128 },
        "Too many evidence links"
    );
    project.files.insert(
        name(root, &file)?,
        json!({"kind":"manifest","sha256":digest(&data),"dirty":dirty.contains_key(&file)}),
    );
    let mut sources = BTreeMap::new();
    let mut evidence = BTreeMap::new();

    for check in checks {
        let table = check.get("table").is_some();
        if table {
            ensure!(
                extended
                    && check.get("csv").is_some()
                    && ["anchor", "observed", "row", "column", "kind"]
                        .iter()
                        .all(|k| check.get(k).is_none()),
                "Use a table label and CSV with schema 2"
            );
        }
        let source_paths = if check.get("anchor").is_some() || table {
            ensure!(
                check.get("claim").is_none() && check.get("file").is_none(),
                "Do not combine labels with literal claims."
            );
            let anchor = check[if table { "table" } else { "anchor" }]
                .as_str()
                .context("Missing Typst label")?;
            project
                .labels
                .iter()
                .filter(|l| l["value"] == anchor)
                .filter_map(|label| label["path"].as_str())
                .collect::<Vec<_>>()
        } else {
            ensure!(extended, "Literal claims require schema 2.");
            let (key, _) = super::paper_claims::validate(check)?;
            let path = root.join(key);
            ensure!(
                name(root, &path)? == key
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("typ")),
                "Use a project-relative Typst file for a claim."
            );
            // Never let a manifest cause the editor to open an unrelated source.
            if project
                .files
                .get(key)
                .is_some_and(|file| file["kind"] == "source")
            {
                vec![key]
            } else {
                Vec::new()
            }
        };
        for key in source_paths {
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
    outputs(root, &config, dirty, project, &mut remaining)?;
    paper_evidence::evaluate(
        checks,
        &sources,
        &project.files,
        &project.labels,
        &project.citations,
    )
}
