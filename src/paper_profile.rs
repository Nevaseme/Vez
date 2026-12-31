// SPDX-License-Identifier: GPL-3.0-or-later
//! Submission rules are data, not scripts. Only examine static markup and the
//! current private PDF. Never copy the forbidden-term list into a report.
use super::{
    paper_project::{Buffers, Project, digest, name, read_file},
    paper_scan::Item,
    preview_root,
};
use anyhow::{Context as _, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

pub(super) const LIMIT: usize = 64 << 10;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rules {
    schema: u32,
    min_pages: Option<u32>,
    max_pages: Option<u32>,
    paper: Option<String>,
    pdf_standard: Option<String>,
    min_image_dpi: Option<u32>,
    max_characters: Option<u32>,
    max_abstract_characters: Option<u32>,
    abstract_heading: Option<String>,
    #[serde(default)]
    required_headings: Vec<String>,
    #[serde(default)]
    forbidden_terms: Vec<String>,
    #[serde(default)]
    forbid_unused_references: bool,
}

impl Rules {
    fn validate(&self) -> Result<()> {
        ensure!(self.schema == 1, "Expected submission profile schema 1.");
        if let Some(name) = &self.pdf_standard {
            super::paper_compile::pdf_standard(name)?;
        }
        ensure!(
            self.min_image_dpi
                .is_none_or(|dpi| (1..=9600).contains(&dpi)),
            "Expected minImageDpi between 1 and 9600"
        );
        let min = self.min_pages.unwrap_or(1);
        let max = self.max_pages.unwrap_or(4096);
        ensure!(
            min > 0 && min <= max && max <= 4096,
            "Invalid profile page limits."
        );
        ensure!(
            matches!(
                self.paper.as_deref(),
                None | Some("a4" | "letter" | "a5" | "b5")
            ),
            "Unsupported profile paper size."
        );
        ensure!(
            self.max_characters != Some(0)
                && self.max_abstract_characters != Some(0)
                && (self.abstract_heading.is_none() || self.max_abstract_characters.is_some()),
            "Invalid character limits or abstract heading."
        );
        ensure!(
            self.forbidden_terms.len() <= 64
                && self.required_headings.len() <= 64
                && self
                    .forbidden_terms
                    .iter()
                    .chain(&self.required_headings)
                    .chain(&self.abstract_heading)
                    .all(|s| !s.is_empty()
                        && s.trim() == s
                        && s.len() <= 256
                        && !s.chars().any(char::is_control)),
            "Invalid terms or headings in submission profile."
        );
        ensure!(
            self.min_pages.is_some()
                || self.max_pages.is_some()
                || self.pdf_standard.is_some()
                || self.min_image_dpi.is_some()
                || self.paper.is_some()
                || self.max_characters.is_some()
                || self.max_abstract_characters.is_some()
                || self.forbid_unused_references
                || !self.required_headings.is_empty()
                || !self.forbidden_terms.is_empty(),
            "No submission rules selected."
        );
        Ok(())
    }
}

pub(super) struct Profile {
    path: String,
    stamp: Value,
    rules: Rules,
    characters: u64,
    abstract_chars: u64,
    abstract_level: Option<usize>,
    found_abstract: bool,
    warnings: Vec<Value>,
}

pub(super) fn load(root: &Path, input: &Value, dirty: &Buffers) -> Result<Option<Profile>> {
    if input.is_null() {
        return Ok(None);
    }
    let raw = input.as_str().context("Expected a submission profile.")?;
    ensure!(
        !raw.is_empty() && raw.len() <= 1024 && raw.trim() == raw && !raw.contains(':'),
        "Invalid profile file name."
    );
    let key = if raw.ends_with(".json") {
        raw.replace('\\', "/")
    } else {
        ensure!(
            raw.chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_')),
            "Use a profile name or a project-relative .json path."
        );
        format!(".vez/profiles/{raw}.json")
    };
    ensure!(
        key.split('/')
            .all(|s| !matches!(s, "" | "." | "..") && !s.ends_with(['.', ' '])),
        "Expected a project-relative JSON path."
    );
    let path = root.join(&key);
    ensure!(
        name(root, &path)? == key && preview_root::plain(root, &path) && path.is_file(),
        "Use a regular submission profile file inside this project."
    );
    let edit = dirty.get(&path);
    let bytes = if let Some(text) = edit {
        ensure!(text.len() <= LIMIT, "Submission profile exceeds 64 KiB.");
        text.as_bytes().to_owned()
    } else {
        read_file(&path, LIMIT)?
    };
    let rules: Rules =
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
            .ok()
            .context("Invalid submission profile JSON. Check names and types.")?;
    rules.validate()?;
    Ok(Some(Profile {
        path: key,
        stamp: json!({"kind":"profile","dirty":edit.is_some(),"sha256":digest(&bytes)}),
        rules,
        characters: 0,
        abstract_chars: 0,
        abstract_level: None,
        found_abstract: false,
        warnings: Vec::new(),
    }))
}

impl Profile {
    pub fn attach(project: &mut Project, settings: &mut Value) -> Result<()> {
        if let Some(p) = project.profile.as_ref() {
            ensure!(
                project.files.len() < 1500 && !project.files.contains_key(&p.path),
                "Use a dedicated submission profile file."
            );
            if let Some(name) = &p.rules.pdf_standard {
                ensure!(
                    settings["pdfStandard"].is_null()
                        || settings["pdfStandard"].as_str() == Some(name.as_str()),
                    "PDF standard conflicts with submission profile"
                );
                settings["pdfStandard"] = json!(name);
            }
            if let Some(dpi) = p.rules.min_image_dpi {
                settings["minImageDpi"] = json!(dpi);
            }
            settings["profile"] = json!({"path":p.path,"sha256":p.stamp["sha256"]});
            project.files.insert(p.path.clone(), p.stamp.clone());
        }
        Ok(())
    }

    pub fn needs_text(&self) -> bool {
        self.rules.max_characters.is_some()
            || self.rules.max_abstract_characters.is_some()
            || !self.rules.forbidden_terms.is_empty()
    }

    pub fn needs_pages(&self) -> bool {
        self.rules.min_pages.is_some()
            || self.rules.max_pages.is_some()
            || self.rules.paper.is_some()
            || self.rules.min_image_dpi.is_some()
    }

    pub fn heading(&mut self, item: &Item) {
        let title = &item.value;
        let label = title
            .rsplit_once('<')
            .filter(|(_, s)| s.ends_with('>') && !s.contains(char::is_whitespace));
        let title = label.map_or(title.as_str(), |(s, _)| s.trim_end());
        self.rules
            .required_headings
            .retain(|name| !title.eq_ignore_ascii_case(name));
        if self.abstract_level.is_some_and(|level| item.level <= level) {
            self.abstract_level = None;
        }
        if self.rules.abstract_heading.as_ref().map_or_else(
            || title.eq_ignore_ascii_case("abstract") || matches!(title, "要旨" | "概要"),
            |name| title.eq_ignore_ascii_case(name),
        ) {
            self.abstract_level = Some(item.level);
            self.found_abstract = true;
        }
    }

    pub fn fragment(
        &mut self,
        path: &str,
        text: &str,
        item: &Item,
        heading_end: usize,
        row: usize,
        column: usize,
    ) {
        let part = &text[item.start..item.end];
        if item.kind == "prose" && item.start >= heading_end {
            let n = part.chars().filter(|c| !c.is_whitespace()).count() as u64;
            self.characters += n;
            if self.abstract_level.is_some() {
                self.abstract_chars += n;
            }
        }
        // Only the first hit per rule. The message cannot leak an author name
        // even when an editor or CI prints every warning.
        self.rules.forbidden_terms.retain(|term| {
            let Some(at) = part.find(term.as_str()) else { return true };
            let before = &part[..at];
            let line = row + before.bytes().filter(|&c| c == b'\n').count();
            let col = before.rsplit_once('\n').map_or_else(|| column + before.chars().count(), |(_, end)| 1 + end.chars().count());
            let start = item.start + at;
            self.warnings.push(json!({"origin":"vez","severity":"warning","code":"VEZ_FORBIDDEN_TERM",
                "message":"Possible identifying text. Review before submission.",
                "path":path,"kind":"source","start":start,"end":start+term.len(),"line":line,"column":col}));
            false
        });
    }

    fn warn(&mut self, code: &str, message: String) {
        self.warnings
            .push(json!({"origin":"vez","severity":"warning","code":code,"message":message}));
    }

    fn pages(&mut self, data: &Value) -> bool {
        if !self.needs_pages() {
            return true;
        }
        if self.rules.min_image_dpi.is_some() && !data["images"].is_array() {
            return false;
        }
        let Some(pages) = data["pages"].as_u64() else {
            return false;
        };
        if self.rules.min_pages.is_some_and(|n| pages < n as u64)
            || self.rules.max_pages.is_some_and(|n| pages > n as u64)
        {
            self.warn(
                "VEZ_PAGE_COUNT",
                format!("{pages} pages. Check submission page limits."),
            );
        }
        let (w, h) = match self.rules.paper.as_deref() {
            Some("a4") => (595.28, 841.89),
            Some("a5") => (419.53, 595.28),
            Some("b5") => (498.90, 708.66),
            Some("letter") => (612., 792.),
            _ => return true,
        };
        let Some(sizes) = data["pageSizes"]
            .as_array()
            .filter(|s| s.len() == pages as usize)
        else {
            return false;
        };
        for (i, size) in sizes.iter().enumerate() {
            let (Some(x), Some(y)) = (size[0].as_f64(), size[1].as_f64()) else {
                return false;
            };
            if (x.min(y) - w).abs() > 1. || (x.max(y) - h).abs() > 1. {
                self.warn(
                    "VEZ_PAPER_SIZE",
                    format!("Expected {} paper.", self.rules.paper.as_ref().unwrap()),
                );
                self.warnings.last_mut().unwrap()["page"] = json!(i + 1);
            }
        }
        true
    }

    pub fn finish(
        mut self,
        data: &Value,
        compiled: bool,
        bibliography: &str,
        unused: usize,
        diagnostics: &mut Vec<Value>,
    ) -> (&'static str, Value) {
        let pages = self.pages(data);
        let standard = self.rules.pdf_standard.is_none() || compiled;
        if !standard {
            diagnostics.push(
                json!({"origin":"vez","severity":"info","code":"VEZ_PROFILE_INCOMPLETE",
                "message":"The requested PDF standard requires successful compilation."}),
            );
        }
        if let Some(limit) = self.rules.max_characters
            && self.characters > limit as u64
        {
            self.warn(
                "VEZ_CHARACTER_LIMIT",
                format!("Body exceeds {limit} characters."),
            );
        }
        if let Some(limit) = self.rules.max_abstract_characters {
            if !self.found_abstract {
                self.warn(
                    "VEZ_ABSTRACT_MISSING",
                    "No static abstract heading found.".into(),
                );
            } else if self.abstract_chars > limit as u64 {
                self.warn(
                    "VEZ_ABSTRACT_LIMIT",
                    format!("Abstract exceeds {limit} characters."),
                );
            }
        }
        for name in std::mem::take(&mut self.rules.required_headings) {
            self.warn(
                "VEZ_HEADING_MISSING",
                format!("Required heading missing: {name}"),
            );
        }
        let references = !self.rules.forbid_unused_references || bibliography != "unverifiable";
        if self.rules.forbid_unused_references && references && unused > 0 {
            self.warn(
                "VEZ_UNUSED_REFERENCES",
                format!("{unused} bibliography entries have no static citation."),
            );
        }
        if !pages || !references {
            diagnostics.push(
                json!({"origin":"vez","severity":"info","code":"VEZ_PROFILE_INCOMPLETE",
                "message":if !pages {"Page checks require a compiled PDF and the local PDF worker."}
                else {"Dynamic citations prevent a complete unused-reference check."}}),
            );
        }
        diagnostics.extend(self.warnings);
        let mut counts = json!({});
        if self.rules.max_characters.is_some() {
            counts["bodyCharacters"] = json!(self.characters);
        }
        if self.rules.max_abstract_characters.is_some() {
            counts["abstractCharacters"] =
                json!(self.found_abstract.then_some(self.abstract_chars));
        }
        (
            if pages && references && standard {
                "checked"
            } else {
                "unverifiable"
            },
            counts,
        )
    }
}
