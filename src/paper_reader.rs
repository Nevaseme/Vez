// SPDX-License-Identifier: GPL-3.0-or-later
//! Headless part of the editor's report reader. No path, command or offset
//! from a selected JSON file is ever passed directly to the editor.
use super::paper;
use anyhow::{Context as _, Result, ensure};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    path::{Component, Path, PathBuf},
};

fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    ensure!(path.is_file(), "Expected a regular file");
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "File exceeds {} MiB",
        limit >> 20
    );
    Ok(bytes)
}

fn read_report(path: PathBuf) -> Result<Value> {
    let data = read_file(&path, 16 << 20)?;
    let mut value: Value =
        serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))?;
    ensure!(
        matches!(
            value["coverage"]["compile"].as_str(),
            Some("checked" | "not_run" | "unverifiable")
        ),
        "Expected a Vez manuscript report"
    );
    // Historical comparisons in CLI output are not part of the current
    // revision. Regenerate them only on an explicit comparison request.
    value
        .as_object_mut()
        .context("Expected a report")?
        .remove("comparison");
    value.as_object_mut().unwrap().remove("diagnosticDiff");
    Ok(value)
}

fn check(
    root: &Path,
    main: &Path,
    options: &Value,
    dirty: &BTreeMap<PathBuf, String>,
    exe: impl FnOnce() -> Result<PathBuf>,
    saved: Option<&Value>,
) -> Result<Value> {
    let source_only = saved.is_some_and(|v| v["coverage"]["compile"] == "not_run");
    let exe = (!source_only).then(exe).transpose()?;
    let mut options = options.clone();
    // Preserve the request on a failed compile as well. No PDF worker runs
    // without a fresh PDF. Never inherit executables or external search paths.
    if saved.is_some_and(|v| v["conditions"]["layout"] == true) {
        if options.is_null() {
            options = serde_json::json!({});
        }
        options["layout"] = Value::Bool(true);
    }
    if saved.is_some_and(|v| v["conditions"]["strict"] == true) {
        options["strict"] = Value::Bool(true);
    }
    if let Some(saved) = saved
        && saved["conditions"]["checks"].is_array()
    {
        // The same closed set of check names is validated by paper::check.
        options["checks"] = saved["conditions"]["checks"].clone();
    }
    if let Some(profile) = saved.and_then(|v| v["conditions"]["profile"]["path"].as_str()) {
        // Only a bounded, non-linked, project-relative JSON file can be used.
        // Verify its fresh hash and the whole local report before navigation.
        options["profile"] = Value::String(profile.to_owned());
    }
    paper::check(root, main, &options, dirty, exe.as_deref())
}

pub fn inspect(
    root: &Path,
    main: &Path,
    options: &Value,
    dirty: &BTreeMap<PathBuf, String>,
    exe: impl FnOnce() -> Result<PathBuf>,
    saved: Option<PathBuf>,
) -> Result<Value> {
    let saved = saved.map(read_report).transpose()?;
    let report = check(root, main, options, dirty, exe, saved.as_ref())?;
    if let Some(saved) = saved {
        paper::verify(&saved, &report)?;
    }
    Ok(report)
}

pub fn compare(
    root: &Path,
    main: &Path,
    options: &Value,
    dirty: &BTreeMap<PathBuf, String>,
    exe: impl FnOnce() -> Result<PathBuf>,
    previous: PathBuf,
) -> Result<Value> {
    let previous = read_report(previous)?;
    let mut current = check(root, main, options, dirty, exe, Some(&previous))?;
    current["comparison"] = paper::compare(&previous, &current)?;
    current["diagnosticDiff"] = paper::diagnostic_diff(&previous, &current)?;
    Ok(current)
}

#[derive(PartialEq)]
pub struct Stamp<V> {
    pub version: V,
    pub dirty: bool,
    pub conflict: bool,
}

// Guard edits made while a worker or the picker was open. A newly opened
// clean buffer is fine; unrelated files do not invalidate the manuscript.
pub fn current<V: PartialEq>(
    root: &Path,
    report: &Value,
    before: &BTreeMap<PathBuf, Stamp<V>>,
    after: &BTreeMap<PathBuf, Stamp<V>>,
) -> bool {
    let Some(files) = report["files"].as_object() else {
        return false;
    };
    files.iter().all(|(name, entry)| {
        let path = root.join(name);
        let old = before.get(&path);
        let new = after.get(&path);
        let dirty = entry["dirty"] == true;
        old.is_some_and(|v| v.dirty) == dirty
            && new.is_some_and(|v| v.dirty) == dirty
            && old.is_none_or(|v| !v.conflict)
            && new.is_none_or(|v| !v.conflict)
            && (old.is_none() || old == new)
    })
}

pub struct Target {
    pub path: String,
    pub anchor: Anchor,
}

#[derive(Clone, Copy)]
pub enum Anchor {
    Text { line: usize, column: usize },
    Pdf { page: Option<usize> },
}

impl Target {
    pub fn from_item(report: &Value, item: &Value) -> Option<Self> {
        let path = item["path"].as_str()?;
        if !Path::new(path)
            .components()
            .all(|p| matches!(p, Component::Normal(_)))
            || path.is_empty()
            || path.contains([':', '\\'])
        {
            return None;
        }
        let file = &report["files"][path];
        let ext = Path::new(path).extension()?.to_str()?;
        match file["kind"].as_str()? {
            "source" if ext.eq_ignore_ascii_case("typ") => {}
            "bibliography"
                if ["bib", "yaml", "yml"]
                    .iter()
                    .any(|e| ext.eq_ignore_ascii_case(e)) => {}
            "asset" | "csv" if ext.eq_ignore_ascii_case("csv") => {}
            "asset" | "pdf"
                if ext.eq_ignore_ascii_case("pdf")
                    && file["dirty"] == false
                    && file["validPdf"] != false =>
            {
                let page = if item["page"].is_null() {
                    None
                } else {
                    Some(
                        usize::try_from(item["page"].as_u64()?)
                            .ok()
                            .filter(|page| *page > 0)?,
                    )
                };
                return Some(Self {
                    path: path.to_owned(),
                    anchor: Anchor::Pdf { page },
                });
            }
            _ => return None,
        }
        let line = usize::try_from(item["line"].as_u64()?).ok()?;
        let column = usize::try_from(item["column"].as_u64()?).ok()?;
        (line > 0 && column > 0).then(|| Self {
            path: path.to_owned(),
            anchor: Anchor::Text { line, column },
        })
    }

    /// Zed keeps UTF-8 offsets in a normalized buffer. This also handles a
    /// clean tab that has not yet reloaded a file changed by another process.
    pub fn offset(&self, root: &Path, report: &Value, text: &str) -> Result<usize> {
        let Anchor::Text { line, column } = self.anchor else {
            anyhow::bail!("Expected a text target")
        };
        let file = &report["files"][&self.path];
        let disk;
        let bytes = if file["dirty"] == true {
            text.as_bytes()
        } else {
            disk = read_file(&root.join(&self.path), 32 << 20)?;
            let raw = std::str::from_utf8(&disk)?;
            let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
            ensure!(
                raw.lines().eq(text.lines()) && raw.ends_with('\n') == text.ends_with('\n'),
                "Reload the updated source and check again"
            );
            &disk
        };
        ensure!(
            file["sha256"] == format!("{:x}", Sha256::digest(bytes)),
            "Source changed since inspection"
        );
        let mut at = if line == 1 {
            0
        } else {
            text.match_indices('\n')
                .nth(line - 2)
                .context("Missing line")?
                .0
                + 1
        };
        let mut chars = text[at..].chars();
        for _ in 1..column {
            at += chars
                .next()
                .filter(|ch| *ch != '\n')
                .context("Missing column")?
                .len_utf8();
        }
        Ok(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn editor_opens_verified_source_only_reports_and_rejects_changed_positions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let main = root.join("main.typ");
        let saved = root.join("inspection.json");
        let text = "= 序章\n日本語😀 #cite(label(\"a/b\"))\n";
        std::fs::write(&main, format!("\u{feff}{}", text.replace('\n', "\r\n")))?;
        let mut report = paper::check(root, &main, &Value::Null, &BTreeMap::new(), None)?;
        let open = || {
            inspect(
                root,
                &main,
                &Value::Null,
                &BTreeMap::new(),
                || panic!("source-only report started Tinymist"),
                Some(saved.clone()),
            )
        };
        std::fs::write(&saved, format!("\u{feff}{report}"))?;
        let verified = open()?;
        let item = &verified["citations"][0];
        let target = Target::from_item(&verified, item).unwrap();
        let offset = target.offset(root, &verified, text)?;
        assert_eq!(offset, text.find("#cite").unwrap());
        assert!(target.offset(root, &verified, "= 古いタブ\n").is_err());
        let draft = format!("= 追記\n{text}");
        let edits = BTreeMap::from([(main.clone(), draft.clone())]);
        let unsaved = paper::check(root, &main, &Value::Null, &edits, None)?;
        let changed = Target::from_item(&unsaved, &unsaved["citations"][0]).unwrap();
        assert_eq!(
            changed.offset(root, &unsaved, &draft)?,
            draft.find("#cite").unwrap()
        );
        assert!(changed.offset(root, &unsaved, text).is_err());
        assert!(paper::verify(&verified, &unsaved).is_err());
        report["citations"][0]["path"] = json!("../other.typ");
        assert!(Target::from_item(&verified, &report["citations"][0]).is_none());
        std::fs::write(&saved, report.to_string())?;
        assert!(open().is_err());
        Ok(())
    }

    #[test]
    fn comparison_rechecks_csv_and_never_uses_historical_locations() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let main = root.join("main.typ");
        let saved = root.join("before.json");
        let csv = "id,value\n測定🧪,1.3\n";
        std::fs::write(root.join("table.csv"), csv.replace('\n', "\r\n"))?;
        std::fs::write(
            root.join("main.vez.json"),
            json!({"schema":1,"checks":[
                {"id":"rate","anchor":"rate","csv":"table.csv","row":2,"column":2}
            ]})
            .to_string(),
        )?;
        std::fs::write(&main, "#box[3] <rate>\n")?;
        let before = paper::check(root, &main, &Value::Null, &BTreeMap::new(), None)?;
        let mut history = before.clone();
        history["comparison"] = json!([{"id":"fake","change":"resolved","path":"../external.csv"}]);
        std::fs::write(&saved, history.to_string())?;
        let no_compiler = || panic!("source-only report started Tinymist");
        assert_eq!(
            before,
            inspect(
                root,
                &main,
                &Value::Null,
                &BTreeMap::new(),
                no_compiler,
                Some(saved.clone())
            )?
        );
        history["findings"][0]["path"] = json!("../external.typ");
        std::fs::write(&saved, history.to_string())?;
        let draft = "追記\n#box[1.3] <rate>\n";
        std::fs::write(&main, draft)?;
        let report = compare(
            root,
            &main,
            &Value::Null,
            &BTreeMap::new(),
            no_compiler,
            saved,
        )?;
        assert_eq!(report["comparison"][0]["change"], "resolved");
        assert!(!report.to_string().contains("external"));
        let finding = &report["findings"][0];
        let claim = Target::from_item(&report, finding).unwrap();
        assert_eq!(
            claim.offset(root, &report, draft)?,
            draft.find("1.3").unwrap()
        );
        let cell = Target::from_item(&report, &finding["evidence"]).unwrap();
        assert_eq!(cell.offset(root, &report, csv)?, csv.find("1.3").unwrap());
        Ok(())
    }

    #[test]
    fn only_current_project_pdf_targets_get_a_page() {
        let mut report =
            json!({"files":{"proof.pdf":{"kind":"pdf","dirty":false,"validPdf":true}}});
        let item = json!({"path":"proof.pdf","page":3});
        let target = Target::from_item(&report, &item).unwrap();
        assert!(matches!(target.anchor, Anchor::Pdf { page: Some(3) }));
        assert!(Target::from_item(&report, &json!({"path":"proof.pdf","page":0})).is_none());
        assert!(Target::from_item(&report, &json!({"path":"other.pdf","page":3})).is_none());
        report["files"]["proof.pdf"]["validPdf"] = json!(false);
        assert!(Target::from_item(&report, &item).is_none());
    }

    #[test]
    fn guard_tracks_dirty_chapters_saves_and_conflicts() {
        let root = Path::new("demo");
        let stamp = |version, dirty, conflict| Stamp {
            version,
            dirty,
            conflict,
        };
        let report = json!({"files":{"main.typ":{"dirty":false},"chapter.typ":{"dirty":true}}});
        let before = BTreeMap::from([(root.join("chapter.typ"), stamp(1, true, false))]);
        let mut after = BTreeMap::from([
            (root.join("main.typ"), stamp(0, false, false)),
            (root.join("other.typ"), stamp(9, true, false)),
            (root.join("chapter.typ"), stamp(1, true, false)),
        ]);
        assert!(current(root, &report, &before, &after));
        for changed in [
            stamp(2, true, false),
            stamp(1, false, false),
            stamp(1, true, true),
        ] {
            after.insert(root.join("chapter.typ"), changed);
            assert!(!current(root, &report, &before, &after));
        }
        after.remove(&root.join("chapter.typ"));
        assert!(!current(root, &report, &before, &after));
    }
}
