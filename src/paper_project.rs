// SPDX-License-Identifier: GPL-3.0-or-later
//! Resolve literal project dependencies once, in source order. The compiler
//! sees a private snapshot, including dirty buffers, never a mixture of editions.
use super::{paper_scan, preview_root};
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

const TEXT: usize = 32 << 20;
const ASSETS: usize = 512 << 20;
const MAX_ITEMS: usize = 50_000;
pub type Buffers = BTreeMap<PathBuf, String>;

pub fn name(root: &Path, path: &Path) -> Result<String> {
    let part = path.strip_prefix(root).context("Outside the project")?;
    ensure!(
        !part.as_os_str().is_empty()
            && part.components().all(|p| matches!(p, Component::Normal(_))),
        "Invalid project path"
    );
    let value = part.to_str().context("Non-Unicode project path")?;
    ensure!(
        !value.contains(':') && !value.chars().any(char::is_control),
        "Invalid file name"
    );
    #[cfg(unix)]
    ensure!(!value.contains('\\'), "Ambiguous project path");
    Ok(value.replace('\\', "/"))
}

pub(super) fn read_file(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = File::open(path)?;
    ensure!(file.metadata()?.is_file(), "Expected an ordinary file");
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "Manuscript exceeds inspection limit");
    Ok(bytes)
}

pub fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

// Stream large assets directly to the snapshot. Even a source-only inspection
// must notice changes to a referenced image or data file.
pub(super) fn transfer(
    mut input: impl Read,
    mut output: impl Write,
    budget: &mut usize,
) -> Result<String> {
    let mut hash = Sha256::new();
    let mut buf = [0u8; 64 << 10];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        *budget = budget
            .checked_sub(n)
            .context("Project assets exceed 512 MiB")?;
        hash.update(&buf[..n]);
        output.write_all(&buf[..n])?;
    }
    Ok(format!("{hash:x}", hash = hash.finalize()))
}

// Preserve input order for the source scanner and package manifests. Small
// projects and read-only inspections don't need a worker pool.
pub(super) fn batch<T: Sync, R: Send>(
    files: &[T],
    staged_bytes: usize,
    process: impl Fn(&T) -> Result<R> + Sync,
) -> Result<Vec<R>> {
    if staged_bytes == 0 || files.len() < 4 || (staged_bytes < 128 << 10 && files.len() < 16) {
        return files.iter().map(process).collect();
    }
    std::thread::scope(|scope| {
        let mut jobs = Vec::new();
        let process = &process;
        let mut chunks = files.chunks(files.len().div_ceil(4));
        let first = chunks.next().unwrap();
        for chunk in chunks {
            jobs.push(std::thread::Builder::new().spawn_scoped(scope, move || {
                chunk.iter().map(process).collect::<Result<Vec<_>>>()
            })?);
        }
        let mut results = first.iter().map(process).collect::<Result<Vec<_>>>()?;
        for job in jobs {
            results.extend(
                job.join()
                    .map_err(|_| anyhow::anyhow!("Snapshot worker failed"))??,
            );
        }
        Ok(results)
    })
}

#[derive(Default)]
pub struct Project {
    pub files: BTreeMap<String, Value>,
    pub headings: Vec<Value>,
    pub mapping: Option<super::paper_mapping::Hints>,
    pub citations: Vec<Value>,
    pub labels: Vec<Value>,
    pub references: Vec<Value>,
    pub unresolved: Vec<Value>,
    pub packages: BTreeSet<String>,
    pub package_requests: Vec<Value>,
    pub diagnostics: Vec<Value>,
    pub bibliography: BTreeSet<String>,
    pub declarations: usize,
    pub lint: super::paper_lint::State,
    pub profile: Option<super::paper_profile::Profile>,
    fragments: usize,
    context: bool,
    heading_path: Vec<(usize, String)>,
    context_size: usize,
    pub incomplete: bool,
    scanned: BTreeSet<String>,
    text: usize,
    assets: usize,
    items: usize,
}

struct Snapshot<'a> {
    root: &'a Path,
    dirty: &'a Buffers,
    output: Option<&'a Path>,
    pending: Vec<(String, Vec<u8>)>,
    queued: usize,
}

impl Project {
    #[allow(dead_code)]
    pub fn read(root: &Path, main: &Path, dirty: &Buffers, output: Option<&Path>) -> Result<Self> {
        Self::read_with_context(
            root,
            main,
            dirty,
            output,
            false,
            Default::default(),
            None,
            false,
        )
    }

    pub fn read_with_context(
        root: &Path,
        main: &Path,
        dirty: &Buffers,
        output: Option<&Path>,
        context: bool,
        checks: super::paper_lint::Checks,
        profile: Option<super::paper_profile::Profile>,
        mapping: bool,
    ) -> Result<Self> {
        let mut project = Self {
            context,
            mapping: mapping.then(Default::default),
            profile,
            ..Self::default()
        };
        project.lint.checks = checks;
        let mut input = Snapshot {
            root,
            dirty,
            output,
            pending: Vec::new(),
            queued: 0,
        };
        project.source(&mut input, main, 0)?;
        input.flush(&mut project.files)?;
        let labels: BTreeSet<_> = project
            .labels
            .iter()
            .map(|l| &l["value"])
            .filter_map(Value::as_str)
            .collect();
        // An @reference can name a local figure or a bibliographic entry. Mark
        // ambiguous references explicitly; only #cite is known unconditionally.
        project.citations.retain(|entry| {
            let local = entry["kind"] == "ref"
                && entry["value"]
                    .as_str()
                    .is_some_and(|key| labels.contains(key));
            if local {
                project.references.push(entry.clone());
            }
            !local
        });
        Ok(project)
    }

    fn source(&mut self, input: &mut Snapshot<'_>, path: &Path, depth: usize) -> Result<()> {
        let file = name(input.root, path)?;
        if !self.scanned.insert(file.clone()) {
            return Ok(());
        }
        ensure!(
            depth < 64 && self.files.len() < 1500,
            "Too many included sources"
        );
        let edit = input.dirty.get(path);
        let raw = if let Some(text) = edit {
            ensure!(text.len() <= TEXT - self.text, "Manuscript exceeds 32 MiB");
            text.as_bytes().to_vec()
        } else {
            ensure!(
                preview_root::plain(input.root, path) && path.is_file(),
                "Unsafe source: {file}"
            );
            read_file(path, TEXT - self.text)?
        };
        self.text += raw.len();
        // Source already staged as an asset? Check that the bytes agree.
        let defer = input.output.is_some() && !self.files.contains_key(&file);
        let sha = if defer { None } else { Some(digest(&raw)) };
        if let Some(previous) = self.files.get(&file) {
            ensure!(
                previous["sha256"].as_str() == sha.as_deref() && sha.is_some(),
                "File changed while building the snapshot: {file}"
            );
        }
        self.files.insert(
            file.clone(),
            json!({"kind":"source","sha256":sha,"dirty":edit.is_some()}),
        );
        let text = std::str::from_utf8(&raw).context("Expected a UTF-8 source")?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut row = 1usize;
        let mut col = 1usize;
        let mut cursor = 0usize;
        let scan = paper_scan::with_checks(
            text,
            self.lint.checks,
            self.profile.as_ref().is_some_and(|p| p.needs_text()),
        );
        if let Some(hints) = self.mapping.as_mut() {
            hints.fonts.extend(scan.fonts);
        }
        self.declarations += scan.declarations;
        let mut items = scan.items;
        self.items += items.len();
        ensure!(self.items <= MAX_ITEMS, "Too many manuscript items");
        self.fragments += scan.fragments.len();
        ensure!(
            self.fragments <= 200_000,
            "Too many text fragments for this profile"
        );
        items.extend(scan.fragments);
        items.sort_by_key(|v| v.start);
        let mut heading_end = 0;
        for item in items {
            // Scan each byte at most once, including on long single-line drafts.
            for c in text[cursor..item.start].chars() {
                if c == '\n' {
                    row += 1;
                    col = 1;
                } else {
                    col += 1;
                }
            }
            cursor = item.start;
            if let Some(profile) = &mut self.profile {
                if matches!(item.kind, "prose" | "literal") {
                    profile.fragment(&file, text, &item, heading_end, row, col);
                    continue;
                }
                if item.kind == "heading" && !item.conditional {
                    heading_end = item.end;
                    profile.heading(&item);
                }
            }
            let mut entry = json!({"path":file,"line":row,"column":col,"start":item.start,"end":item.end,
                                   "kind":item.kind,"value":item.value});
            if let Some(hints) = self.mapping.as_mut() {
                hints.record(&file, &item, text, scan.figures.contains(&item.start));
            }
            match item.kind {
                "heading" => {
                    entry["level"] = json!(item.level);
                    if self.context {
                        while self
                            .heading_path
                            .last()
                            .is_some_and(|(level, _)| *level >= item.level)
                        {
                            self.heading_path.pop();
                        }
                        ensure!(self.heading_path.len() < 64, "Too many heading levels.");
                        self.heading_path
                            .push((item.level, item.value.chars().take(256).collect()));
                    }
                    self.headings.push(entry);
                }
                "label" => {
                    if item.conditional {
                        entry["conditional"] = json!(true);
                    }
                    self.labels.push(entry)
                }
                "cite" | "ref" => {
                    if item.conditional {
                        entry["conditional"] = json!(true);
                    }
                    if self.context {
                        let context = super::paper_citations::context(
                            text,
                            item.start,
                            item.end,
                            &self.heading_path,
                        );
                        self.context_size += serde_json::to_vec(&context)?.len();
                        ensure!(
                            self.context_size <= 16 << 20,
                            "Citation contexts exceed 16 MiB."
                        );
                        entry["context"] = context;
                    }
                    self.citations.push(entry);
                }
                "unit"
                | "object-label"
                | "VEZ_STALE_RESEARCH_OUTPUT"
                | "VEZ_FIGURE_NO_CAPTION"
                | "VEZ_DRAFT_MARKER"
                | "VEZ_HARDCODED_REF" => {
                    self.lint.record(entry, &mut self.diagnostics);
                }
                "package" => self.package_requests.push(entry),
                "unresolved" => {
                    self.incomplete |= !matches!(item.value.as_str(), "cite" | "ref" | "label");
                    self.unresolved.push(entry);
                }
                "include" | "import" | "asset" | "bibliography" => {
                    let Some(dep) =
                        preview_root::target(input.root, path.parent().unwrap(), &item.value)
                            .filter(|p| p != input.root)
                    else {
                        self.incomplete = true;
                        self.unresolved.push(entry);
                        continue;
                    };
                    let rel = name(input.root, &dep)?;
                    if item.kind == "bibliography" {
                        self.bibliography.insert(rel.clone());
                    }
                    let edit = input.dirty.get(&dep);
                    ensure!(
                        self.files.len() < 1500 || self.files.contains_key(&rel),
                        "Too many dependencies"
                    );
                    if edit.is_none() && !dep.try_exists()? {
                        self.files.insert(
                            rel.clone(),
                            json!({"kind":"missing","sha256":null,"dirty":false}),
                        );
                        entry["origin"] = json!("vez");
                        entry["code"] = json!("VEZ_MISSING_DEPENDENCY");
                        entry["severity"] = json!("error");
                        entry["message"] = json!(format!("Missing project file: {rel}"));
                        self.diagnostics.push(entry);
                        continue;
                    }
                    if edit.is_none() && (!preview_root::plain(input.root, &dep) || !dep.is_file())
                    {
                        self.incomplete = true;
                        self.unresolved.push(entry);
                        continue;
                    }
                    if matches!(item.kind, "include" | "import") {
                        self.source(input, &dep, depth + 1)?;
                    } else if let Some(previous) = self.files.get_mut(&rel) {
                        // A bibliography can also be read as data. Keep its
                        // specific role without copying or charging it twice.
                        if item.kind == "bibliography" && previous["kind"] == "asset" {
                            previous["kind"] = json!("bibliography");
                        }
                    } else {
                        let output = input.create(&rel)?;
                        let mut remaining = ASSETS - self.assets;
                        let mut sink = std::io::sink();
                        let mut output = output;
                        let writer: &mut dyn Write = match &mut output {
                            None => &mut sink,
                            Some(file) => file,
                        };
                        let hash = match edit {
                            Some(text) => transfer(text.as_bytes(), writer, &mut remaining)?,
                            None => transfer(File::open(&dep)?, writer, &mut remaining)?,
                        };
                        self.assets = ASSETS - remaining;
                        self.files.insert(
                            rel,
                            json!({"kind":item.kind,"sha256":hash,"dirty":edit.is_some()}),
                        );
                    }
                }
                _ => anyhow::bail!("Unsupported scanner item"),
            }
        }
        if defer {
            input.queued += raw.len();
            input.pending.push((file, raw));
            if input.queued >= 4 << 20 || input.pending.len() >= 128 {
                input.flush(&mut self.files)?;
            }
        }
        Ok(())
    }
}

impl Snapshot<'_> {
    fn flush(&mut self, files: &mut BTreeMap<String, Value>) -> Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let hashes = batch(&self.pending, self.queued, |(name, bytes)| {
            self.create(name)?
                .context("Missing snapshot destination")?
                .write_all(bytes)?;
            Ok(digest(bytes))
        })?;
        for ((name, _), hash) in self.pending.drain(..).zip(hashes) {
            files.get_mut(&name).context("Missing source")?["sha256"] = json!(hash);
        }
        self.queued = 0;
        Ok(())
    }

    fn create(&self, relative: &str) -> Result<Option<File>> {
        let Some(dir) = self.output else {
            return Ok(None);
        };
        let path = dir.join(relative);
        fs::create_dir_all(path.parent().unwrap())?;
        Ok(Some(File::create_new(path)?))
    }
}

#[allow(dead_code)]
pub fn revalidate(root: &Path, report: &Value) -> Result<()> {
    revalidate_with(root, &Value::Null, report)
}

pub fn revalidate_with(root: &Path, options: &Value, report: &Value) -> Result<()> {
    super::paper_packages::revalidate(root, options, report)?;
    let files = report["files"]
        .as_object()
        .context("No dependencies in report")?;
    ensure!(
        !files.is_empty() && files.len() <= 1500,
        "Invalid dependency list"
    );
    let manifest =
        super::paper_links::manifest(root, report["main"].as_str().context("Missing main file")?);
    if !files.contains_key(&name(root, &manifest)?) {
        ensure!(
            !manifest.try_exists()?,
            "Evidence links added since inspection"
        );
    }
    let settings = &report["conditions"];
    ensure!(
        settings["fontDigests"] == super::paper_fonts::fingerprint(root, &settings["fonts"])?,
        "Font files changed since inspection"
    );
    let mut remaining = TEXT + ASSETS + super::paper_profile::LIMIT;
    for (key, entry) in files {
        if entry["dirty"] == true {
            continue;
        } // Owner checks buffer versions.
        let path = root.join(key);
        ensure!(key == &name(root, &path)?, "Unsafe dependency");
        if entry["kind"] == "missing" {
            ensure!(!path.try_exists()?, "File added since inspection: {key}");
        } else {
            ensure!(
                preview_root::plain(root, &path) && path.is_file(),
                "File unavailable: {key}"
            );
            let hash = transfer(File::open(path)?, std::io::sink(), &mut remaining)?;
            ensure!(
                entry["sha256"] == hash,
                "File changed since inspection: {key}"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_chapter_staging_is_private_and_matches_read_only_hashes() -> Result<()> {
        let project = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let root = project.path();
        let mut source = String::new();
        let mut dirty = Buffers::new();
        for n in 0..12 {
            let path = root.join(format!("{n}.typ"));
            fs::write(&path, format!("= Chapter {n}\n// {}", "a".repeat(16 << 10)))?;
            if n == 2 {
                dirty.insert(path, "= Pending edit".into());
            }
            source.push_str(&format!("#include \"{n}.typ\"\n"));
        }
        let main = root.join("main.typ");
        fs::write(&main, source)?;
        let direct = Project::read(root, &main, &dirty, None)?;
        assert_eq!(fs::read_dir(output.path())?.count(), 0);
        let staged = Project::read(root, &main, &dirty, Some(output.path()))?;
        assert_eq!(direct.files, staged.files);
        assert_eq!(direct.headings, staged.headings);
        for (file, info) in &staged.files {
            fs::write(root.join(file), "edited later")?;
            assert_eq!(digest(&fs::read(output.path().join(file))?), info["sha256"]);
        }
        assert!(Project::read(root, &main, &dirty, Some(output.path())).is_err());
        Ok(())
    }

    #[test]
    fn reading_a_bibliography_as_data_keeps_one_snapshot_and_its_role() -> Result<()> {
        let project = tempfile::tempdir()?;
        let root = project.path();
        let main = root.join("main.typ");
        let bib = root.join("refs.bib");
        fs::write(&bib, "on disk")?;
        fs::write(root.join("chapter.typ"), "#bibliography(\"refs.bib\")")?;
        for (text, dirty) in [
            ("#read(\"refs.bib\")\n#include \"chapter.typ\"", true),
            ("#include \"chapter.typ\"\n#read(\"refs.bib\")", false),
        ] {
            fs::write(&main, text)?;
            let mut buffers = Buffers::new();
            if dirty {
                buffers.insert(bib.clone(), "edited".into());
            }
            let output = tempfile::tempdir()?;
            let snapshot = Project::read(root, &main, &buffers, Some(output.path()))?;
            let expected = if dirty { "edited" } else { "on disk" };
            assert_eq!(
                snapshot.files["refs.bib"],
                json!({
                    "kind": "bibliography", "dirty": dirty, "sha256": digest(expected.as_bytes())
                })
            );
            assert_eq!(snapshot.assets, expected.len());
            assert_eq!(
                fs::read_to_string(output.path().join("refs.bib"))?,
                expected
            );
        }
        Ok(())
    }
}
