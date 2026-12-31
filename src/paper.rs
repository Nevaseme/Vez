// SPDX-License-Identifier: GPL-3.0-or-later
//! One result contract, shared by the standalone CLI and Zed. Input from a
//! report never provides a command, navigation target, or source of edits.
pub use super::paper_compare::{compare, diagnostic_diff};
#[allow(unused_imports)]
pub use super::paper_project::{revalidate, revalidate_with};
use super::{
    paper_compile,
    paper_project::{Buffers, Project, digest, name},
};
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

const SCHEMA: u32 = 1;
pub const RULES: &str = "manuscript/4";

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
    if let Some(name) = options.get("pdfStandard") {
        settings["pdfStandard"] = json!(paper_compile::pdf_standard(
            name.as_str().context("Expected PDF standard")?
        )?);
    }
    let staging = exe.map(|_| tempfile::tempdir()).transpose()?;
    let dir = staging.as_ref().map(|dir| dir.path());
    let checks = super::paper_lint::Checks::parse(&options["checks"])?;
    settings["checks"] = checks.names();
    let profile = super::paper_profile::load(root, &options["profile"], dirty)?;
    let layout = options["layout"] == true;
    let mut project = Project::read_with_context(
        root,
        &root.join(&main),
        dirty,
        dir,
        false,
        checks,
        profile,
        layout,
    )?;
    super::paper_profile::Profile::attach(&mut project, &mut settings)?;
    let packages = (exe.is_some() && !project.package_requests.is_empty())
        .then(tempfile::tempdir)
        .transpose()?;
    let package_dir = packages.as_ref().map(|dir| dir.path());
    settings["packageDigests"] =
        super::paper_packages::snapshot(root, options, &mut project, package_dir)?;
    if let Some(target) = pdf {
        let destination = target
            .parent()
            .context("Missing PDF destination")?
            .canonicalize()?
            .join(target.file_name().context("Missing output name")?);
        super::paper_packages::validate_destination(
            root,
            options,
            &settings["packageDigests"],
            &destination,
        )?;
    }
    let (bibliography, records, unused) =
        super::paper_citations::inspect(root, &mut project, dirty)?;
    let mut findings = super::paper_links::inspect(root, &main, dirty, &mut project)?;
    let pdf_quote = super::paper_quotes::verify(root, &mut findings, &mut settings, options)?;
    project.lint.labels(
        &project.labels,
        &project.references,
        &findings,
        !project.unresolved.is_empty(),
        &mut project.diagnostics,
    );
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
    ensure!(
        !layout || exe.is_some(),
        "Layout inspection requires compilation"
    );
    settings["layout"] = json!(layout);
    settings["strict"] = json!(options["strict"] == true);
    let mut diagnostics = project.diagnostics;
    let mut compilation = "not_run";
    let mut success = None;
    let mut generated = None;
    if let (Some(exe), Some(dir)) = (exe, dir) {
        if project.incomplete {
            compilation = "unverifiable";
        } else {
            let mut run =
                paper_compile::compile(exe, dir, &dir.join(&main), &settings, pdf, package_dir)?;
            compilation = "checked";
            settings["tinymist"] = json!(run.version);
            success = Some(run.pdf.is_some());
            super::paper_citations::merge(
                &mut diagnostics,
                &mut run.diagnostics,
                run.pdf.is_some(),
            );
            generated = Some(run);
        }
    }
    let mut page_data = Value::Null;
    let layout_coverage = if !layout {
        "not_run"
    } else if let Some(path) = generated.as_ref().and_then(|run| run.pdf.as_ref()) {
        page_data = super::paper_pdf::layout(path, &mut diagnostics)?;
        "checked"
    } else {
        "unverifiable"
    };
    let min_dpi = settings["minImageDpi"].as_u64();
    if !layout
        && min_dpi.is_some()
        && let Some(pdf) = generated.as_ref().and_then(|run| run.pdf.as_ref())
    {
        page_data = super::paper_pdf::report(pdf, "manuscript").unwrap_or_default();
    }
    if page_data.is_object() && (layout || min_dpi.is_some()) {
        super::paper_pdf::check_images(&page_data, min_dpi.unwrap_or(150), &mut diagnostics)?;
    }
    let mapping = match (project.mapping, layout_coverage) {
        (Some(hints), "checked") => hints.apply(
            &page_data,
            &mut project.headings,
            &mut project.references,
            &mut project.labels,
            &mut diagnostics,
        ),
        _ => layout_coverage,
    };
    let (profile_coverage, counts) = if let Some(profile) = project.profile {
        if profile.needs_pages()
            && min_dpi.is_none()
            && !layout
            && let Some(path) = generated.as_ref().and_then(|run| run.pdf.as_ref())
        {
            page_data = super::paper_pdf::report(path, "sizes").unwrap_or_default();
        }
        profile.finish(
            &page_data,
            success == Some(true),
            bibliography,
            unused,
            &mut diagnostics,
        )
    } else {
        ("not_run", Value::Null)
    };
    let pages = &page_data["pages"];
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
        "schema":SCHEMA, "command": if pdf.is_some() {"compile"} else {"check"}, "rules":RULES, "pages":pages, "revision":revision, "main":main, "dirty":dirty,
        "conditions":settings, "success":success,
        "bibliography":{"entries":records,"unused":(bibliography=="checked").then_some(unused)},
        "coverage":{"pdfQuote":pdf_quote,"profile":profile_coverage,"bibliography":bibliography,"compile":compilation,"layout":layout_coverage, "structure":if project.unresolved.is_empty() {"checked"} else {"unverifiable"},
                    "pageMapping":mapping, "evidence":evidence},
        "findings":findings,
        "files":project.files, "headings":project.headings, "citations":project.citations,
        "labels":project.labels, "references":project.references, "unresolved":project.unresolved
    });
    if !counts.is_null() {
        result["profileCounts"] = counts;
    }
    // Preserve source order within a severity. A new advisory must never
    // displace the first blocking compiler error in editor or CLI output.
    diagnostics.sort_by_key(|issue| match issue["severity"].as_str() {
        Some("error") => 0,
        Some("warning") => 1,
        _ => 2,
    });
    result["diagnostics"] = Value::Array(diagnostics);
    result["ok"] = json!(status(&result) == 0);
    revalidate_with(root, options, &result)?;
    let settings = &result["conditions"];
    let files = &result["files"];
    let validate_destination = |path: &Path| -> Result<()> {
        let dest = if path.exists() {
            path.canonicalize()?
        } else {
            path.parent()
                .context("Missing output directory")?
                .canonicalize()?
                .join(path.file_name().context("Missing output name")?)
        };
        super::paper_packages::validate_destination(
            root,
            options,
            &settings["packageDigests"],
            &dest,
        )?;
        for key in files.as_object().unwrap().keys() {
            let input = canonical.join(key);
            ensure!(
                dest != input && (!input.exists() || dest != input.canonicalize()?),
                "Output is a project dependency"
            );
        }
        Ok(())
    };
    if let Some(dir) = options["renderIssues"].as_str() {
        ensure!(
            layout && pdf.is_none(),
            "Issue rendering requires check --layout"
        );
        let rendered = match generated.as_ref().and_then(|run| run.pdf.as_ref()) {
            Some(path) => super::paper_pdf::render_issues(
                path,
                &result["diagnostics"],
                Path::new(dir),
                validate_destination,
            )?,
            None => json!([]),
        };
        result["renderedPages"] = rendered;
    } else if let (Some(pdf), Some(candidate)) = (pdf, generated.and_then(|run| run.pdf))
        && status(&result) == 0
    {
        validate_destination(pdf)?;
        candidate.persist(pdf).context("Cannot publish the PDF")?;
    }
    Ok(result)
}

/// The CLI exit status and the decision to publish the new PDF must agree.
pub fn status(report: &Value) -> u8 {
    if report["success"] == false
        || (report["conditions"]["strict"] == true
            && report["findings"].as_array().is_some_and(|items| {
                items.iter().any(|item| {
                    item["state"] != "consistent"
                        || (matches!(item["kind"].as_str(), Some("citation" | "qualitative"))
                            && item["evidence"]["quoteStatus"] != "found")
                })
            }))
        || report["diagnostics"].as_array().is_some_and(|ds| {
            ds.iter().any(|d| {
                d["severity"] == "error"
                    || (d["severity"] == "warning" && report["conditions"]["strict"] == true)
            })
        })
    {
        1
    } else if report["coverage"]["compile"] == "unverifiable"
        || report["coverage"]["profile"] == "unverifiable"
        || report["coverage"]["structure"] == "unverifiable"
        || report["coverage"]["bibliography"] == "unverifiable"
            && report["coverage"]["compile"] != "checked"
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
