// SPDX-License-Identifier: GPL-3.0-or-later
//! Verification and suggested edits never scan a manuscript or its attachments.
use crate::{paper_bib, paper_project, preview_root};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) struct Library {
    pub path: PathBuf,
    pub relative: String,
    pub sha256: String,
    pub text: String,
    pub entries: Vec<paper_bib::Record>,
}

pub(super) fn read(root: &Path, main: &Path, explicit: &[PathBuf]) -> Result<Vec<Library>> {
    ensure!(
        main.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("typ"))
            && main.is_file()
            && preview_root::plain(root, main),
        "Expected a project .typ file"
    );
    // Match canonical roots, even with Windows short names, case differences
    // and extended prefixes. Check links on the original path before use.
    let mut paths = Vec::new();
    for path in explicit {
        let canonical = path.canonicalize()?;
        let relative = canonical
            .strip_prefix(root.canonicalize()?)
            .context("Bibliography outside the project")?;
        let original_base = path
            .ancestors()
            .nth(relative.components().count())
            .context("Invalid path")?;
        ensure!(
            original_base.canonicalize()? == root.canonicalize()?
                && preview_root::plain(original_base, path),
            "Linked bibliography"
        );
        paths.push(root.join(relative));
    }
    if paths.is_empty() {
        for entry in fs::read_dir(main.parent().context("Missing project directory")?)? {
            let entry = entry?;
            if paper_bib::supported(&entry.path()) && entry.file_type()?.is_file() {
                paths.push(entry.path());
                ensure!(
                    paths.len() == 1,
                    "Multiple possible bibliographies. Select files with --bib."
                );
            }
        }
        ensure!(
            !paths.is_empty(),
            "No bibliography beside the source. Supply --bib FILE."
        );
    }
    paths.sort();
    paths.dedup();
    ensure!(paths.len() <= 128, "Too many bibliographies");
    let mut remaining = 32 << 20;
    let mut count = 0;
    let mut libraries = Vec::new();
    for path in paths {
        let relative = paper_project::name(root, &path)?;
        ensure!(
            paper_bib::supported(&path) && preview_root::plain(root, &path) && path.is_file(),
            "Expected a project bibliography"
        );
        let bytes = paper_project::read_file(&path, remaining)?;
        remaining -= bytes.len();
        let sha256 = paper_project::digest(&bytes);
        let text = String::from_utf8(bytes)?;
        let entries = paper_bib::parse_with_identifiers(&path, &text, false, true)?;
        count += entries.len();
        ensure!(count <= paper_bib::MAX_ENTRIES, "Too many entries");
        libraries.push(Library {
            path,
            relative,
            sha256,
            text,
            entries,
        });
    }
    ensure!(count > 0, "No bibliography entries");
    Ok(libraries)
}
