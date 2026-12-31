// SPDX-License-Identifier: GPL-3.0-or-later
//! Opt-in external bibliography verification. Providers never see a Record.
use crate::{
    bib_files,
    paper_bib::{self, Record},
    paper_project, preview_root,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[path = "bib_http.rs"]
mod http;
#[path = "bib_services.rs"]
mod services;
use http::{Fetch, Service};

#[derive(Clone, Copy, Default)]
pub struct Options {
    pub retractions: bool,
    pub offline: bool,
    pub suggest: bool,
}

#[derive(Debug, Serialize)]
enum Query {
    Doi(String),
    PubMed(String),
    Arxiv(String),
    Citation {
        title: String,
        family: String,
        year: String,
    },
}

fn normalized(s: &str) -> String {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn surname(s: &str) -> String {
    let name = s
        .split_once(',')
        .map(|(name, _)| name)
        .unwrap_or_else(|| s.split_whitespace().next_back().unwrap_or(""));
    normalized(name)
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn arxiv(s: &str) -> Option<&str> {
    let value = s.strip_prefix("arXiv:").unwrap_or(s).trim();
    let base = match value.rsplit_once('v') {
        Some((id, v)) if digits(v) => id,
        _ => value,
    };
    let valid = if let Some((archive, number)) = base.split_once('/') {
        !archive.is_empty()
            && archive.starts_with(|c: char| c.is_ascii_alphabetic())
            && archive
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
            && number.len() == 7
            && digits(number)
    } else if let Some((m, n)) = base.split_once('.') {
        m.len() == 4 && (4..=5).contains(&n.len()) && digits(m) && digits(n)
    } else {
        false
    };
    (valid && value.len() <= 64).then_some(value)
}

impl Query {
    fn from_entry(r: &Record) -> Option<Self> {
        if let Some(doi) = paper_bib::doi(&r.doi) {
            return Some(Self::Doi(doi));
        }
        if digits(&r.pmid) && r.pmid.len() <= 10 {
            return Some(Self::PubMed(r.pmid.clone()));
        }
        if let Some(id) = arxiv(&r.arxiv) {
            return Some(Self::Arxiv(id.into()));
        }
        // An invalid or unsupported identifier does not authorize a title search.
        if !r.doi.is_empty() || !r.pmid.is_empty() || !r.arxiv.is_empty() {
            return None;
        }
        let title = normalized(&r.title);
        let family = surname(r.authors.first()?);
        if title.is_empty()
            || title.len() > 512
            || family.is_empty()
            || family.len() > 100
            || !digits(&r.year)
            || r.year.len() != 4
        {
            return None;
        }
        Some(Self::Citation {
            title,
            family,
            year: r.year.clone(),
        })
    }
}

#[derive(Serialize, Deserialize, Debug, Default, Clone)]
struct Work {
    provider: String,
    title: String,
    year: String,
    family: String,
    doi: String,
    retracted: bool,
    published_doi: Option<String>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Snapshot {
    checked: u64,
    work: Option<Work>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cache {
    schema: u8,
    entries: BTreeMap<String, Snapshot>,
}

const LIMIT: usize = 8 << 20;

fn cache_path(root: &Path, create: bool) -> Result<PathBuf> {
    let mut dir = root.to_path_buf();
    for name in [".vez", "cache"] {
        dir.push(name);
        if dir.symlink_metadata().is_ok() {
            ensure!(
                preview_root::plain(root, &dir) && dir.is_dir(),
                "Invalid cache directory"
            );
        } else if create {
            fs::create_dir(&dir)?;
        }
    }
    let path = dir.join("refs-verify.json");
    if path.symlink_metadata().is_ok() {
        ensure!(
            preview_root::plain(root, &path) && path.is_file(),
            "Invalid cache file"
        );
    }
    Ok(path)
}

impl Cache {
    fn load(root: &Path) -> Result<Self> {
        let path = cache_path(root, false)?;
        if !path.try_exists()? {
            return Ok(Self {
                schema: 1,
                entries: BTreeMap::new(),
            });
        }
        let data: Self = serde_json::from_slice(&paper_project::read_file(&path, LIMIT)?)?;
        ensure!(
            data.schema == 1
                && data.entries.iter().all(|(k, v)| k.len() == 64
                    && k.bytes().all(|b| b.is_ascii_hexdigit())
                    && serde_json::to_vec(v).is_ok_and(|v| v.len() <= 8192)),
            "Invalid verification cache"
        );
        Ok(data)
    }
    fn save(&self, root: &Path) -> Result<()> {
        let path = cache_path(root, true)?;
        let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        serde_json::to_writer(&mut file, self)?;
        ensure!(
            file.as_file().metadata()?.len() <= LIMIT as u64,
            "Verification cache full"
        );
        file.as_file().sync_all()?;
        cache_path(root, false)?;
        file.persist(path)?;
        Ok(())
    }
}

fn classify(row: &Record, work: &Work, suggest: bool, output: &mut Value) -> &'static str {
    let mut differences = Vec::new();
    let mut proposals = Vec::new();
    let author = row.authors.first().map(|s| surname(s)).unwrap_or_default();
    let doi = paper_bib::doi(&row.doi).unwrap_or_else(|| row.doi.clone());
    for (name, before, after) in [
        ("title", &row.title, &work.title),
        ("year", &row.year, &work.year),
        ("firstAuthorFamily", &author, &work.family),
        ("doi", &doi, &work.doi),
    ] {
        if after.is_empty() || (name == "doi" && work.published_doi.is_some()) {
            continue;
        }
        let differs = if name == "doi" {
            before != after
        } else {
            normalized(before) != normalized(after)
        };
        if !differs {
            continue;
        }
        let patch = json!({"field":name,"from":before,"to":after});
        if !before.is_empty() {
            differences.push(patch.clone());
        }
        if suggest && (name != "firstAuthorFamily" || !before.is_empty()) {
            proposals.push(patch)
        }
    }
    let status = if work.retracted {
        "retracted"
    } else if work.published_doi.is_some() {
        "preprint_published"
    } else if !differences.is_empty() {
        "mismatch"
    } else {
        "verified"
    };
    output["provider"] = json!(work.provider);
    output["differences"] = json!(differences);
    if let Some(doi) = &work.published_doi {
        output["publishedDoi"] = json!(doi);
    }
    if suggest {
        output["suggestions"] = json!(proposals);
    }
    status
}

pub fn verify(root: &Path, main: &Path, bib: &[PathBuf], options: Options) -> Result<Value> {
    run(root, main, bib, options, &mut http::Client::default())
}

fn run(
    root: &Path,
    main: &Path,
    bib: &[PathBuf],
    options: Options,
    client: &mut impl Fetch,
) -> Result<Value> {
    let libraries = bib_files::read(root, main, bib)?;
    let mut cache = Cache::load(root)?;
    let mut entries = Vec::new();
    let mut counts = BTreeMap::<&str, usize>::new();
    let mut fresh = BTreeMap::new();
    let mut changed = false;
    let end = Instant::now() + Duration::from_secs(60);
    for library in libraries {
        for record in library.entries {
            let mut item = json!({"key":record.key,"source":record.location(&library.relative),
                "sha256":library.sha256,"cached":false});
            let status = if let Some(query) = Query::from_entry(&record) {
                let key =
                    paper_project::digest(&serde_json::to_vec(&(&query, options.retractions))?);
                let failure = if options.offline {
                    item["cached"] = json!(cache.entries.contains_key(&key));
                    (!cache.entries.contains_key(&key)).then_some("cache_miss")
                } else {
                    *fresh.entry(key.clone()).or_insert_with(|| {
                        let deadline = end.min(Instant::now() + Duration::from_secs(10));
                        if deadline <= Instant::now() {
                            return Some("deadline");
                        }
                        match services::lookup(client, &query, options.retractions, deadline) {
                            Ok(work) => {
                                let checked = SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_secs();
                                cache
                                    .entries
                                    .insert(key.clone(), Snapshot { checked, work });
                                changed = true;
                                None
                            }
                            Err(_) => Some("lookup_failed"),
                        }
                    })
                };
                if let Some(reason) = failure {
                    item["reason"] = json!(reason);
                    "network_error"
                } else {
                    let snapshot = &cache.entries[&key];
                    item["checkedAtUnix"] = json!(snapshot.checked);
                    match &snapshot.work {
                        Some(work) => classify(&record, work, options.suggest, &mut item),
                        None => "not_found",
                    }
                }
            } else {
                item["reason"] = json!("insufficient_metadata");
                "network_error"
            };
            item["status"] = json!(status);
            *counts.entry(status).or_default() += 1;
            entries.push(item);
        }
    }
    if changed {
        cache.save(root)?
    }
    Ok(
        json!({"entries":entries,"counts":counts,"offline":options.offline,
        "retractions":options.retractions,"complete":!counts.contains_key("network_error")}),
    )
}

#[cfg(test)]
#[path = "bib_verify_tests.rs"]
mod tests;
