// SPDX-License-Identifier: GPL-3.0-or-later
//! Optional read-only access to project references, corrections and review
//! suggestions. Run these operations off the UI thread on a trusted snapshot.
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    ops::Range,
    path::{Path, PathBuf},
};

// Compile the same implementations as the editor. Keep file mutation helpers
// private and expose only data and edits for the host to review.
#[allow(dead_code)]
#[path = "../../src/paper_bib.rs"]
mod paper_bib;
#[allow(dead_code)]
#[path = "../../src/paper_lint.rs"]
mod paper_lint;
#[allow(dead_code)]
#[path = "../../src/paper_scan.rs"]
mod paper_scan;
#[path = "../../src/paper_paths.rs"]
mod preview_root;
#[allow(dead_code)]
#[path = "../../src/research_inputs.rs"]
mod research_inputs;
#[path = "../../src/writing_corrections.rs"]
mod writing_corrections;
#[allow(dead_code)]
#[path = "../../src/writing_files.rs"]
mod writing_files;
#[allow(dead_code)]
#[path = "../../src/writing_library.rs"]
mod writing_library;
#[path = "../../src/writing_review.rs"]
mod writing_review;

pub use writing_library::{Entry, doi, parse as parse_bibtex};

/// UTF-8 byte offsets into the original snapshot. Check the buffer revision
/// and write permissions before applying one of these edits.
#[derive(Debug, Deserialize, PartialEq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

#[derive(Debug, Deserialize)]
pub struct Reviews {
    pub version: String,
    pub rows: Vec<Review>,
}

#[derive(Debug, Deserialize)]
pub struct Review {
    pub quote: String,
    pub replacement: Option<String>,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub comment: String,
}

pub struct Manuscript<'a> {
    root: &'a Path,
    file: &'a Path,
    main: Option<&'a Path>,
    text: String,
    selection: Range<usize>,
}

impl<'a> Manuscript<'a> {
    /// The host selects the project root and active file. Never take these
    /// parameters from a report, citation field or other document content.
    pub fn new(
        root: &'a Path,
        file: &'a Path,
        main: Option<&'a Path>,
        text: String,
        selection: Range<usize>,
    ) -> Result<Self> {
        ensure!(
            root.is_absolute()
                && root.is_dir()
                && preview_root::plain(root.parent().unwrap_or(root), root),
            "Choose a project folder."
        );
        for path in std::iter::once(file).chain(main) {
            ensure!(
                preview_root::plain(root, path) && path.is_file(),
                "Choose a regular file in this project."
            );
        }
        ensure!(
            text.get(selection.clone()).is_some(),
            "Invalid UTF-8 selection"
        );
        Ok(Self {
            root,
            file,
            main,
            text,
            selection,
        })
    }

    /// Resolve chapter labels only when the cursor is on a reference.
    pub fn corrections(&self) -> Result<Vec<Edit>> {
        let pos = self.selection.start;
        let (line, at) =
            writing_corrections::line(self.text[..pos].chars().rev(), self.text[pos..].chars())?;
        let labels = if writing_corrections::needs_labels(&line, at) {
            writing_corrections::labels(self.root, self.file, self.main, &self.text)?
        } else {
            Default::default()
        };
        writing_corrections::suggest(&line, at, pos - at, &labels)
            .into_iter()
            .map(|value| Ok(serde_json::from_value(value)?))
            .collect()
    }

    fn paths(&self) -> Result<Value> {
        Ok(json!({
            "root": serde_json::to_value(self.root)?,
            "file": serde_json::to_value(self.file)?,
        }))
    }

    pub fn reviews(&self) -> Result<Reviews> {
        Ok(serde_json::from_value(writing_review::inspect(
            &self.paths()?,
        )?)?)
    }

    /// Reopen the sidecar and reject stale or ambiguous suggestions.
    pub fn suggestion(self, version: &str, index: usize) -> Result<Edit> {
        let mut request = self.paths()?;
        request["text"] = Value::String(self.text);
        request["action"] = json!("apply");
        request["version"] = json!(version);
        request["index"] = json!(index);
        Ok(serde_json::from_value(writing_review::inspect(&request)?)?)
    }

    /// Provide the host's unsaved file list so stale bibliographies are refused.
    pub fn references(self, dirty: &[PathBuf]) -> Result<References> {
        let mut request = self.paths()?;
        request["main"] = serde_json::to_value(self.main)?;
        request["text"] = Value::String(self.text);
        request["start"] = json!(self.selection.start);
        request["end"] = json!(self.selection.end);
        request["dirtyFiles"] = serde_json::to_value(dirty)?;
        Ok(References(writing_library::Library::inspect(request)?))
    }
}

pub struct References(writing_library::Library);

impl References {
    pub fn targets(&self) -> &[PathBuf] {
        &self.0.targets
    }

    pub fn entries(&self, target: &Path) -> Result<Vec<Entry>> {
        self.0.entries(target)
    }

    /// Format the user's chosen keys as a single source edit.
    pub fn citation(&self, keys: &[String]) -> Result<Edit> {
        ensure!(
            !keys.is_empty() && keys.iter().all(|key| !key.is_empty()),
            "Choose a reference."
        );
        Ok(serde_json::from_value(self.0.citation(keys, false, None)?)?)
    }
}
