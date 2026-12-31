// SPDX-License-Identifier: GPL-3.0-or-later
//! Match only static references. Incomplete coverage never proves non-use.
use super::{
    paper_bib::{self, Record},
    paper_project::{self, Buffers, Project},
    preview_root,
};
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub(super) fn context(text: &str, start: usize, end: usize, headings: &[(usize, String)]) -> Value {
    // Work on a bounded UTF-8 window even for a chapter with no sentence stops.
    let before: String = text[..start]
        .chars()
        .rev()
        .take(256)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let after: String = text[end..].chars().take(256).collect();
    let stop = |s: &str, at: usize, ch: char| {
        matches!(ch, '。' | '？' | '！' | '?' | '!' | '\n')
            || (ch == '.'
                && !s
                    .as_bytes()
                    .get(at + 1)
                    .is_some_and(u8::is_ascii_alphanumeric))
    };
    let at = before
        .char_indices()
        .rev()
        .find(|&(i, ch)| stop(&before, i, ch))
        .map(|(i, ch)| i + ch.len_utf8())
        .unwrap_or(0);
    let last = after
        .char_indices()
        .find(|&(i, ch)| stop(&after, i, ch))
        .map(|(i, ch)| i + ch.len_utf8())
        .unwrap_or(after.len());
    let selected: String = text[start..end].chars().take(256).collect();
    json!({"headingPath":headings.iter().map(|(_,s)|s).collect::<Vec<_>>(),
        "sentence":format!("{}{}{}",before[at..].trim_start(),selected,after[..last].trim_end()),
        "before":before[..at].trim(), "after":after[last..].trim()})
}

struct Library {
    records: Vec<(String, Record)>,
    errors: Vec<Value>,
    uncertain: bool,
}
impl Library {
    fn read(root: &Path, project: &Project, dirty: &Buffers, paths: &[PathBuf]) -> Result<Self> {
        let mut files = if paths.is_empty() {
            project
                .bibliography
                .iter()
                .map(|s| root.join(s))
                .collect::<Vec<_>>()
        } else {
            paths.to_vec()
        };
        ensure!(files.len() <= 1500, "Too many bibliographies.");
        files.sort_by_cached_key(|p| (p.to_string_lossy().to_lowercase(), p.clone()));
        files.dedup();
        let mut library = Self {
            records: vec![],
            errors: vec![],
            uncertain: !project.package_requests.is_empty()
                || !project.packages.is_empty()
                || project
                    .unresolved
                    .iter()
                    .chain(project.diagnostics.iter())
                    .any(|e| {
                        matches!(e["kind"].as_str(), Some("package" | "include" | "import"))
                            || (e["kind"] == "unresolved"
                                && matches!(
                                    e["value"].as_str(),
                                    Some(
                                        "cite"
                                            | "ref"
                                            | "label"
                                            | "include"
                                            | "import"
                                            | "eval"
                                            | "bibliography"
                                    )
                                ))
                    }),
        };
        let mut remaining = 32 << 20;
        for path in files {
            let name = paper_project::name(root, &path)?;
            let meta = project.files.get(&name);
            if paths.is_empty() && meta.is_none_or(|m| m["kind"] == "missing") {
                library.uncertain = true;
                continue;
            }
            let saved;
            let bytes = if let Some(edit) = dirty.get(&path) {
                edit.as_bytes()
            } else {
                ensure!(
                    preview_root::plain(root, &path) && path.is_file(),
                    "Select a local bibliography."
                );
                saved = paper_project::read_file(&path, remaining)?;
                &saved
            };
            remaining = remaining
                .checked_sub(bytes.len())
                .context("Bibliographies exceed 32 MiB.")?;
            if let Some(meta) = meta {
                ensure!(
                    meta["sha256"] == paper_project::digest(bytes),
                    "Bibliography changed during inspection."
                );
            }
            let parsed = std::str::from_utf8(bytes)
                .context("Expected a UTF-8 bibliography")
                .and_then(|s| paper_bib::parse(&path, s, false));
            match parsed {
                Ok(rows) => {
                    ensure!(
                        library.records.len() + rows.len() <= paper_bib::MAX_ENTRIES,
                        "Too many bibliography entries."
                    );
                    library
                        .records
                        .extend(rows.into_iter().map(|r| (name.clone(), r)));
                }
                Err(err) => {
                    if !paths.is_empty() {
                        return Err(err);
                    }
                    library.uncertain = true;
                    library.errors.push(
                        json!({"path":name,"kind":"bibliography","line":1,"column":1,
                        "origin":"vez","code":"VEZ_BIB_UNREADABLE","severity":"warning",
                        "message":format!("Bibliography not verified: {err}")}),
                    );
                }
            }
        }
        Ok(library)
    }
    fn groups(&self) -> Vec<Group> {
        let mut by = BTreeMap::new();
        for (i, (_, row)) in self.records.iter().enumerate() {
            by.entry(("key", row.key.clone()))
                .or_insert_with(Vec::new)
                .push(i);
            let arxiv = row
                .arxiv
                .rsplit_once('v')
                .filter(|(_, version)| {
                    !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit())
                })
                .map_or(&*row.arxiv, |(stem, _)| stem);
            for (name, value) in [("doi", &*row.doi), ("pmid", &*row.pmid), ("arxiv", arxiv)] {
                if !value.is_empty() {
                    by.entry((name, value.to_owned())).or_default().push(i);
                }
            }
            if let Some(author) = row.authors.first()
                && !row.title.is_empty()
                && row.year.len() == 4
            {
                let family = author
                    .split_once(',')
                    .map(|(s, _)| s)
                    .or_else(|| author.split_whitespace().next_back())
                    .unwrap_or("");
                let normalize = |s: &str| {
                    s.chars()
                        .filter(|c| c.is_alphanumeric())
                        .flat_map(char::to_lowercase)
                        .collect::<String>()
                };
                let title = normalize(&row.title);
                let family = normalize(family);
                if !family.is_empty() && !title.is_empty() {
                    by.entry((
                        "title-year-author",
                        format!("{title}\n{}\n{family}", row.year),
                    ))
                    .or_default()
                    .push(i);
                }
            }
        }
        let mut seen = BTreeSet::new();
        let mut groups = Vec::new();
        for ((kind, _), indices) in by {
            if indices.len() < 2
                || (kind != "key"
                    && indices
                        .iter()
                        .all(|i| self.records[*i].1.key == self.records[indices[0]].1.key))
            {
                continue;
            }
            if seen.insert(indices.clone()) {
                groups.push(Group { kind, indices });
            }
        }
        groups
    }
}
struct Group {
    kind: &'static str,
    indices: Vec<usize>,
}

fn diagnostic(mut at: Value, code: &str, message: String, error: bool) -> Value {
    at["origin"] = json!("vez");
    at["code"] = json!(code);
    at["severity"] = json!(if error { "error" } else { "warning" });
    at["message"] = Value::String(message);
    at
}

fn missing(record: &Record) -> Vec<&'static str> {
    let mut fields = vec![];
    let kind = record.kind.as_str();
    if !matches!(
        kind,
        "article"
            | "book"
            | "inbook"
            | "inproceedings"
            | "incollection"
            | "thesis"
            | "phdthesis"
            | "mastersthesis"
            | "report"
            | "techreport"
            | "conference"
            | "paper"
            | "proceedings"
    ) {
        return fields;
    }
    if record.title.is_empty() {
        fields.push("title");
    }
    if record.authors.is_empty() {
        fields.push("author/editor");
    }
    if record.year.is_empty() {
        fields.push("year/date");
    }
    if matches!(
        kind,
        "article" | "inproceedings" | "conference" | "incollection"
    ) && record.venue.is_empty()
    {
        fields.push("journal/booktitle");
    }
    fields
}

pub(super) fn inspect(
    root: &Path,
    project: &mut Project,
    dirty: &Buffers,
) -> Result<(&'static str, usize, usize)> {
    if project.declarations == 0 {
        return Ok(("not_run", 0, 0));
    }
    let lib = Library::read(root, project, dirty, &[])?;
    let keys: BTreeSet<_> = lib.records.iter().map(|(_, r)| r.key.as_str()).collect();
    let mut used = BTreeSet::new();
    let mut out = Vec::new();
    for item in &project.citations {
        let key = item["value"].as_str().unwrap_or("");
        if keys.contains(key) {
            used.insert(key);
        } else if out.len() < 4096 {
            out.push(diagnostic(
                item.clone(),
                "VEZ_CITE_UNDEFINED",
                format!("No matching bibliography entry for '{key}'."),
                !lib.uncertain && item["conditional"] != true,
            ));
        }
    }
    for group in lib.groups() {
        let (path, first) = &lib.records[group.indices[0]];
        let duplicate = group.kind == "key";
        for &i in group
            .indices
            .iter()
            .skip(1)
            .take(4096usize.saturating_sub(out.len()))
        {
            let (file, row) = &lib.records[i];
            let mut entry = diagnostic(
                row.location(file),
                if duplicate {
                    "VEZ_BIB_DUPLICATE_KEY"
                } else {
                    "VEZ_BIB_DUPLICATE_WORK"
                },
                if duplicate {
                    format!(
                        "Duplicate key '{}'. First at {path}:{}.",
                        first.key, first.line
                    )
                } else {
                    format!(
                        "'{}' and '{}' may describe the same work ({}).",
                        first.key, row.key, group.kind
                    )
                },
                duplicate,
            );
            entry["related"] = first.location(path);
            entry["match"] = json!(group.kind);
            out.push(entry);
        }
    }
    for item in &project.labels {
        let key = item["value"].as_str().unwrap_or("");
        if out.len() < 4096 && keys.contains(key) {
            out.push(diagnostic(
                item.clone(),
                "VEZ_AMBIGUOUS_REF",
                format!("'{key}' names both a label and a bibliography entry."),
                false,
            ));
        }
    }
    for (path, row) in &lib.records {
        if out.len() >= 4096 {
            break;
        }
        let fields = missing(row);
        if !fields.is_empty() {
            let mut entry = diagnostic(
                row.location(path),
                "VEZ_BIB_MISSING_FIELD",
                format!("'{}' is missing {}.", row.key, fields.join(", ")),
                false,
            );
            entry["fields"] = json!(fields);
            out.push(entry);
        }
    }
    let count = lib.records.len();
    let unused = keys.len().saturating_sub(used.len());
    let uncertain = lib.uncertain || out.len() >= 4096;
    project.diagnostics.extend(lib.errors);
    project.diagnostics.extend(out);
    Ok((
        if uncertain { "unverifiable" } else { "checked" },
        count,
        unused,
    ))
}

pub(super) fn merge(existing: &mut Vec<Value>, extra: &mut Vec<Value>, compiled: bool) {
    // Keep raw Tinymist detail on matching local diagnostics. Do not remove
    // errors elsewhere on a line containing more than one citation.
    let mut index = BTreeMap::new();
    for (i, d) in existing
        .iter_mut()
        .enumerate()
        .filter(|(_, d)| d["code"] == "VEZ_CITE_UNDEFINED")
    {
        // A #cite(...) or #ref(...) error points at the callee, one
        // character beyond the '#' recorded by the source scanner.
        if compiled {
            d["severity"] = json!("warning");
        }
        if let Some(col) = d["column"].as_u64() {
            index.insert(
                (
                    d["path"].as_str().unwrap_or("").to_owned(),
                    d["line"].as_u64(),
                    Some(col + 1),
                ),
                i,
            );
        }
        index.insert(
            (
                d["path"].as_str().unwrap_or("").to_string(),
                d["line"].as_u64(),
                d["column"].as_u64(),
            ),
            i,
        );
    }
    for item in extra.drain(..) {
        let pos = (
            item["path"].as_str().unwrap_or("").to_string(),
            item["line"].as_u64(),
            item["column"].as_u64(),
        );
        if let Some(&i) = index.get(&pos)
            && item["message"].as_str().is_some_and(|s| {
                s.contains("does not exist")
                    || s.contains("not present in the bibliography")
                    || s.contains("unknown label")
                    || s.contains("not found")
            })
            && existing[i]["value"]
                .as_str()
                .is_some_and(|key| item["message"].as_str().is_some_and(|s| s.contains(key)))
        {
            existing[i]["compiler"] = item;
            if existing[i]["compiler"]["severity"] == "error" {
                existing[i]["severity"] = json!("error");
            }
        } else {
            existing.push(item);
        }
    }
}

#[derive(Copy, Clone, Default)]
#[allow(dead_code)]
pub struct ReferenceOptions {
    pub unused: bool,
    pub duplicates: bool,
    pub context: bool,
}

#[allow(dead_code)] // The editor already has a user-selected bibliography.
pub(super) fn locate_key(root: &Path, main: &Path, key: &str) -> Result<String> {
    let project = Project::read(root, main, &Buffers::new(), None)?;
    let lib = Library::read(root, &project, &Buffers::new(), &[])?;
    ensure!(lib.errors.is_empty(), "Cannot read the bibliography.");
    let mut found = lib.records.iter().filter(|(_, row)| row.key == key);
    let (source, _) = found.next().context("Unknown bibliography key.")?;
    ensure!(found.next().is_none(), "Ambiguous bibliography key.");
    Ok(source.clone())
}

#[allow(dead_code)]
pub fn references(
    root: &Path,
    main: &Path,
    bib: &[PathBuf],
    options: ReferenceOptions,
) -> Result<Value> {
    let project = Project::read_with_context(
        root,
        main,
        &Buffers::new(),
        None,
        options.context,
        Default::default(),
        None,
        false,
    )?;
    ensure!(
        !bib.is_empty()
            || (!project.bibliography.is_empty()
                && project
                    .unresolved
                    .iter()
                    .chain(project.diagnostics.iter())
                    .all(|v| v["kind"] != "bibliography"
                        && !(v["kind"] == "unresolved" && v["value"] == "bibliography"))),
        "Expected a readable bibliography. Use --bib FILE."
    );
    let lib = Library::read(root, &project, &Default::default(), bib)?;
    ensure!(
        lib.errors.is_empty(),
        "Could not parse the declared bibliography."
    );
    let mut usages = BTreeMap::<_, Vec<_>>::new();
    for site in &project.citations {
        usages
            .entry(site["value"].as_str().unwrap_or(""))
            .or_default()
            .push(site);
    }
    let mut groups = vec![];
    let mut duplicates = BTreeSet::new();
    if options.duplicates {
        for group in lib.groups() {
            let rows: Vec<_> = group
                .indices
                .into_iter()
                .map(|i| {
                    duplicates.insert(i);
                    let (file, row) = &lib.records[i];
                    row.location(file)
                })
                .collect();
            groups.push(json!({"match":group.kind,"entries":rows}));
        }
    }
    let mut entries = vec![];
    let mut context_bytes = 0;
    for (i, (file, row)) in lib.records.iter().enumerate() {
        let sites = usages.get(row.key.as_str());
        let used = if sites.is_some() {
            Some(true)
        } else if lib.uncertain {
            None
        } else {
            Some(false)
        };
        if (options.unused && used != Some(false))
            || (options.duplicates && !duplicates.contains(&i))
        {
            continue;
        }
        let mut entry = row.metadata();
        entry["source"] = row.location(file);
        let absolute = root.join(file);
        let absolute = absolute.to_str().context("Invalid bibliography path.")?;
        #[cfg(windows)]
        let absolute = absolute.trim_start_matches(r"\\?\").replace('/', "\\");
        entry["file"] = json!(absolute);
        entry["used"] = json!(used);
        if options.context {
            let citations = sites.map(Vec::as_slice).unwrap_or_default();
            context_bytes += serde_json::to_vec(&citations)?.len();
            ensure!(context_bytes <= 32 << 20, "Too many citation contexts.");
            entry["citations"] = json!(citations);
        }
        entries.push(entry);
    }
    let mut result =
        json!({"entries":entries,"coverage":if lib.uncertain{"unverifiable"}else{"checked"}});
    if options.duplicates {
        result["duplicates"] = Value::Array(groups);
    }
    Ok(result)
}
