// SPDX-License-Identifier: GPL-3.0-or-later
//! Search only a specific local reference. A bibliography's arbitrary file or
//! URL fields are never opened, downloaded or handed to a shell.
use crate::{
    paper_citations, paper_links, paper_pdf,
    paper_project::{name, read_file, transfer},
    preview_root,
};
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use std::{fs::File, path::Path, time::Duration};

fn hash(root: &Path, path: &Path) -> Result<String> {
    ensure!(
        preview_root::plain(root, path) && path.is_file(),
        "Select a local reference PDF inside the project."
    );
    let mut remaining = 512 << 20;
    transfer(File::open(path)?, std::io::sink(), &mut remaining)
}

pub fn evidence(
    root: &Path,
    main: &Path,
    key: &str,
    query: Option<&str>,
    file: Option<&str>,
) -> Result<Value> {
    ensure!(
        paper_pdf::available(),
        "This operation requires the desktop package with vez-pdf and PDFium."
    );
    ensure!(
        main.extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("typ"))
            && !key.trim().is_empty()
            && key.len() <= 1024
            && !key.chars().any(char::is_control),
        "Expected a Typst source and bibliography key."
    );
    let source = paper_citations::locate_key(root, main, key)?;
    let manifest = paper_links::manifest(root, &name(root, main)?);
    let mut recorded = Vec::new();
    if (file.is_none() || query.is_none()) && manifest.try_exists()? {
        ensure!(
            preview_root::plain(root, &manifest) && manifest.is_file(),
            "Select a local manifest."
        );
        let data = read_file(&manifest, 1 << 20)?;
        let config: Value =
            serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))?;
        ensure!(
            matches!(config["schema"].as_u64(), Some(1 | 2)),
            "Unsupported evidence manifest."
        );
        for row in config["checks"]
            .as_array()
            .filter(|rows| rows.len() <= 512)
            .context("Invalid checks.")?
        {
            if row["cite"] == key && row["pdf"].is_string() {
                recorded.push(row.clone());
            }
        }
    }
    let path = if let Some(raw) = file {
        root.join(raw.replace('\\', "/"))
    } else if let Some(first) = recorded.first() {
        ensure!(
            recorded.iter().all(|v| v["pdf"] == first["pdf"]),
            "Multiple PDFs recorded. Select one with --pdf."
        );
        root.join(first["pdf"].as_str().unwrap())
    } else {
        let filename =
            preview_root::attachment_name(key).context("Use --pdf for this citation key.")?;
        root.join(&source).with_file_name(filename)
    };
    let relative = name(root, &path)?;
    if let Some(raw) = file {
        ensure!(
            raw.replace('\\', "/") == relative,
            "Use a project-relative PDF filename."
        );
    } else if let Some(first) = recorded.first() {
        ensure!(first["pdf"] == relative, "Invalid reference PDF path.");
    }
    ensure!(
        path.extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("pdf")),
        "Expected a .pdf file."
    );
    let sha = hash(root, &path)?;
    let mut result = if let Some(q) = query {
        ensure!(
            !q.trim().is_empty() && q.len() <= 1024 && !q.chars().any(char::is_control),
            "Invalid search text."
        );
        paper_pdf::quotes(&path, &json!({"query":q}), Duration::from_secs(60))?
    } else {
        let known: Vec<_> = recorded
            .iter()
            .filter(|row| {
                row["pdf"] == relative
                    && row["sha256"]
                        .as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case(&sha))
            })
            .collect();
        if known.is_empty() {
            let meta = paper_pdf::report(&path, "sizes")?;
            json!({"pages":meta["pages"],"matches":[],"recorded":0})
        } else {
            let requests = known
                .iter()
                .map(|row| json!({"page":row["page"],"quote":row["quote"]}))
                .collect::<Vec<_>>();
            let mut data = paper_pdf::quotes(
                &path,
                &json!({"requests":requests}),
                Duration::from_secs(60),
            )?;
            let hits = data["results"]
                .as_array_mut()
                .filter(|rows| rows.len() == known.len())
                .context("Invalid excerpt results.")?;
            for (hit, row) in hits.iter_mut().zip(&known) {
                hit["id"] = row["id"].clone();
                if hit["status"] == "found" {
                    hit["quote"] = row["quote"].clone()
                }
            }
            json!({"matches":data["results"],"pages":data["pages"],"recorded":known.len()})
        }
    };
    ensure!(
        hash(root, &path)? == sha,
        "The reference PDF changed during the search."
    );
    result["path"] = json!(relative);
    result["sha256"] = json!(sha);
    result["key"] = json!(key);
    result["bibliography"] = json!(source);
    Ok(result)
}
