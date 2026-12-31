// SPDX-License-Identifier: GPL-3.0-or-later
//! One result contract, shared by the standalone CLI and Zed. Input from a
//! report file is never a command, a filename to open, or a source of edits.
pub use super::paper_compare::compare;
pub use super::paper_project::revalidate;
use super::{
    paper_compile,
    paper_project::{Buffers, Project, digest, name},
};
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

const SCHEMA: u32 = 1;
const RULES: &str = "manuscript/1";

fn conditions(root: &Path, options: &Value) -> Result<Value> {
    let system = options["system"].as_bool().unwrap_or(true);
    let mut fonts = Vec::new();
    let root_text = root.to_str().context("Invalid project path")?;
    if let Some(paths) = options["fonts"].as_array() {
        for path in paths {
            let path = path.as_str().context("Invalid font directory")?;
            if !path.trim().is_empty() {
                let path = root.join(path.replace("$root", root_text));
                fonts.push(
                    path.canonicalize()
                        .context("Cannot resolve font directory")?,
                );
            }
        }
    }
    let mut inputs = BTreeMap::new();
    if let Some(values) = options["inputs"].as_object() {
        for (k, v) in values {
            ensure!(!k.contains('=') && !k.is_empty(), "Invalid input name");
            inputs.insert(k, v.as_str().context("Tinymist inputs must be strings")?);
        }
    }
    Ok(json!({"root":".","system":system,"fonts":fonts,"inputs":inputs,"tinymist":null}))
}

pub fn check(
    root: &Path,
    main: &Path,
    options: &Value,
    dirty: &Buffers,
    exe: Option<&Path>,
) -> Result<Value> {
    inspect(root, main, options, dirty, exe, None)
}

#[allow(dead_code)] // Also compiled into Zed, whose PDF actions have their own destination picker.
pub fn export(root: &Path, main: &Path, options: &Value, exe: &Path, pdf: &Path) -> Result<Value> {
    ensure!(
        pdf.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf")),
        "Expected a .pdf destination"
    );
    ensure!(
        pdf.is_absolute() && !pdf.is_symlink(),
        "Invalid PDF destination"
    );
    inspect(root, main, options, &Buffers::new(), Some(exe), Some(pdf))
}

fn inspect(
    root: &Path,
    main: &Path,
    options: &Value,
    dirty: &Buffers,
    exe: Option<&Path>,
    pdf: Option<&Path>,
) -> Result<Value> {
    ensure!(
        root.is_absolute()
            && root.is_dir()
            && main
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("typ")),
        "Select a local Typst project and main .typ file"
    );
    let main = name(root, main)?;
    let mut settings = conditions(root, options)?;
    settings["fontDigests"] = super::paper_fonts::fingerprint(root, &settings["fonts"])?;
    let staging = exe.map(|_| tempfile::tempdir()).transpose()?;
    let dir = staging.as_ref().map(|dir| dir.path());
    let mut project = Project::read(root, &root.join(&main), dirty, dir)?;
    let findings = super::paper_links::inspect(root, &main, dirty, &mut project)?;
    let evidence = if findings.is_empty() {
        "not_run"
    } else if findings
        .iter()
        .any(|finding| finding["state"] == "unverifiable")
    {
        "unverifiable"
    } else {
        "checked"
    };
    settings["packages"] = json!(project.packages);
    let dirty = project.files.values().any(|entry| entry["dirty"] == true);
    let mut diagnostics = project.diagnostics;
    let mut compilation = "not_run";
    let mut success = None;
    let mut generated = None;
    if let (Some(exe), Some(dir)) = (exe, dir) {
        if project.incomplete {
            compilation = "unverifiable";
        } else {
            let run = paper_compile::compile(exe, dir, &dir.join(&main), &settings, pdf)?;
            compilation = "checked";
            settings["tinymist"] = json!(run.version);
            success = Some(run.pdf.is_some());
            generated = run.pdf;
            diagnostics.extend(run.diagnostics);
        }
    }
    // Keep project-relative font paths and source identities portable when
    // authors and CI open the same files in different checkout directories.
    let canonical = root.canonicalize()?;
    for path in settings["fonts"].as_array_mut().unwrap() {
        if let Ok(relative) = Path::new(path.as_str().unwrap()).strip_prefix(&canonical) {
            *path = json!(if relative.as_os_str().is_empty() {
                ".".to_owned()
            } else {
                relative.to_string_lossy().replace('\\', "/")
            });
        }
    }
    let mut identity = json!([SCHEMA, RULES, main, settings, project.files]);
    identity.sort_all_objects();
    let revision = digest(&serde_json::to_vec(&identity)?);
    let mut result = json!({
        "schema":SCHEMA, "rules":RULES, "revision":revision, "main":main, "dirty":dirty,
        "conditions":settings, "success":success,
        "coverage":{"compile":compilation, "structure":if project.unresolved.is_empty() {"checked"} else {"unverifiable"},
                    "pageMapping":"not_run", "evidence":evidence},
        "findings":findings,
        "files":project.files, "headings":project.headings, "citations":project.citations,
        "labels":project.labels, "references":project.references, "unresolved":project.unresolved
    });
    result["diagnostics"] = Value::Array(diagnostics);
    revalidate(root, &result)?;
    if let (Some(pdf), Some(candidate)) = (pdf, generated)
        && status(&result) == 0
    {
        let dest = if pdf.exists() {
            pdf.canonicalize()?
        } else {
            pdf.parent()
                .context("Missing PDF destination")?
                .canonicalize()?
                .join(pdf.file_name().context("Missing output name")?)
        };
        for key in result["files"].as_object().unwrap().keys() {
            let input = canonical.join(key);
            ensure!(
                dest != input && (!input.exists() || dest != input.canonicalize()?),
                "PDF is a project dependency"
            );
        }
        candidate.persist(pdf).context("Cannot publish the PDF")?;
    }
    Ok(result)
}

/// The CLI exit status and the decision to publish the new PDF must agree.
pub fn status(report: &Value) -> u8 {
    if report["success"] == false
        || report["diagnostics"]
            .as_array()
            .is_some_and(|ds| ds.iter().any(|d| d["severity"] == "error"))
    {
        1
    } else if report["coverage"]["compile"] == "unverifiable"
        || report["coverage"]["structure"] == "unverifiable"
    {
        3
    } else {
        0
    }
}

/// Only open positions from the fresh local report after this succeeds.
pub fn verify(saved: &Value, current: &Value) -> Result<()> {
    ensure!(
        saved["schema"] == SCHEMA && saved["rules"] == RULES && saved["dirty"] == false,
        "Expected a supported saved Vez report"
    );
    ensure!(
        current["dirty"] == false && saved["revision"] == current["revision"],
        "The manuscript or inspection settings changed. Check it again."
    );
    ensure!(
        saved == current,
        "The report differs from the current local check."
    );
    Ok(())
}
