// SPDX-License-Identifier: GPL-3.0-or-later
//! Separate response readers. Require a matching external ID before accepting
//! any provider's metadata, including retraction and version links.
use super::{Fetch, Query, Service, Work, arxiv, digits, normalized, surname};
use crate::paper_bib::doi;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{fmt::Write, time::Instant};

fn encode(s: &str) -> String {
    let mut encoded = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            encoded.push(b as char)
        } else {
            write!(encoded, "%{b:02X}").unwrap()
        }
    }
    encoded
}

fn doi_path(id: &str) -> String {
    id.split('/').map(encode).collect::<Vec<_>>().join("/")
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("").trim()
}

fn year(s: &str) -> String {
    s.get(..4)
        .filter(|y| digits(y))
        .unwrap_or_default()
        .to_owned()
}

fn validate(work: Work) -> Result<Work> {
    ensure!(
        !work.title.is_empty()
            && work.title.len() <= 2048
            && work.family.len() <= 256
            && serde_json::to_vec(&work)?.len() <= 8192,
        "Invalid metadata"
    );
    Ok(work)
}

fn crossref(v: &Value) -> Result<Work> {
    let id = doi(text(&v["DOI"])).context("Missing Crossref DOI")?;
    let title = text(&v["title"][0]).to_owned();
    let family = text(&v["author"][0]["family"]).to_owned();
    let date = ["published", "issued", "published-print", "published-online"]
        .iter()
        .find_map(|k| v[k]["date-parts"][0][0].as_u64())
        .map(|y| year(&y.to_string()))
        .unwrap_or_default();
    // A notice's update-to points at another work. Only updated-by marks the target.
    let retracted = v["updated-by"]
        .as_array()
        .is_some_and(|list| list.iter().any(|r| r["type"] == "retraction"));
    let published_doi = v["relation"]["is-preprint-of"]
        .as_array()
        .filter(|a| a.len() == 1)
        .and_then(|a| doi(text(&a[0]["id"])))
        .filter(|d| d != &id);
    validate(Work {
        provider: "Crossref".into(),
        title,
        year: date,
        family,
        doi: id,
        retracted,
        published_doi,
    })
}

fn alex(client: &mut impl Fetch, id: &str, deadline: Instant) -> Result<Option<Work>> {
    let path = format!(
        "{}?select=doi,title,publication_year,authorships,is_retracted",
        doi_path(id)
    );
    let Some(response) = client.fetch(Service::OpenAlex, &path, deadline)? else {
        return Ok(None);
    };
    let v: Value = serde_json::from_slice(&response)?;
    ensure!(
        doi(text(&v["doi"])).as_deref() == Some(id),
        "Wrong OpenAlex DOI"
    );
    let date = v["publication_year"]
        .as_u64()
        .map(|y| year(&y.to_string()))
        .unwrap_or_default();
    validate(Work {
        provider: "OpenAlex".into(),
        doi: id.to_owned(),
        title: text(&v["title"]).to_owned(),
        year: date,
        family: surname(text(&v["authorships"][0]["author"]["display_name"])),
        retracted: v["is_retracted"]
            .as_bool()
            .context("Missing retraction status")?,
        published_doi: None,
    })
    .map(Some)
}

fn pubmed(id: &str, response: &[u8]) -> Result<Option<Work>> {
    let v: Value = serde_json::from_slice(response)?;
    let data = &v["result"];
    let ids = data["uids"].as_array().context("Invalid PubMed response")?;
    if ids.is_empty() && data["error"].is_null() && v["error"].is_null() {
        return Ok(None);
    }
    let row = &data[id];
    ensure!(
        ids.len() == 1 && ids[0] == id && row["uid"] == id,
        "Unexpected PMID"
    );
    if text(&row["error"]).starts_with("cannot get document summary") {
        return Ok(None);
    }
    let title = text(&row["title"]).to_owned();
    let author = text(&row["authors"][0]["name"]);
    let family = author
        .rsplit_once(' ')
        .map(|(name, _)| name)
        .unwrap_or(author)
        .to_owned();
    let doi = row["articleids"]
        .as_array()
        .and_then(|items| items.iter().find(|it| it["idtype"] == "doi"))
        .and_then(|it| doi(text(&it["value"])))
        .unwrap_or_default();
    let retracted = row["pubtype"].as_array().is_some_and(|list| {
        list.iter()
            .any(|t| text(t).eq_ignore_ascii_case("Retracted Publication"))
    });
    validate(Work {
        provider: "PubMed".into(),
        title,
        family,
        year: year(text(&row["pubdate"])),
        doi,
        retracted,
        published_doi: None,
    })
    .map(Some)
}

fn atom(id: &str, response: &[u8]) -> Result<Option<Work>> {
    const ATOM: &str = "http://www.w3.org/2005/Atom";
    const ARXIV: &str = "http://arxiv.org/schemas/atom";
    let doc = roxmltree::Document::parse_with_options(
        std::str::from_utf8(response)?,
        roxmltree::ParsingOptions {
            nodes_limit: 20000,
            ..Default::default()
        },
    )?;
    let feed = doc.root_element();
    ensure!(feed.has_tag_name((ATOM, "feed")), "Invalid arXiv feed");
    let mut entries = feed.children().filter(|n| n.has_tag_name((ATOM, "entry")));
    let Some(entry) = entries.next() else {
        ensure!(
            feed.children().any(|n| n
                .has_tag_name(("http://a9.com/-/spec/opensearch/1.1/", "totalResults"))
                && n.text().is_some_and(|s| s.trim() == "0")),
            "Incomplete arXiv feed"
        );
        return Ok(None);
    };
    ensure!(entries.next().is_none(), "Ambiguous arXiv response");
    let field = |namespace: &str, name: &str| {
        entry
            .children()
            .find(|n| n.has_tag_name((namespace, name)))
            .and_then(|n| n.text())
            .unwrap_or("")
            .trim()
    };
    let raw = field(ATOM, "id");
    let found = raw
        .strip_prefix("http://arxiv.org/abs/")
        .or_else(|| raw.strip_prefix("https://arxiv.org/abs/"))
        .and_then(arxiv)
        .context("Invalid arXiv ID")?;
    ensure!(
        found == id
            || found
                .strip_prefix(id)
                .and_then(|s| s.strip_prefix('v'))
                .is_some_and(digits),
        "Wrong arXiv version"
    );
    let title = field(ATOM, "title")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let family = entry
        .children()
        .find(|n| n.has_tag_name((ATOM, "author")))
        .and_then(|n| n.children().find(|c| c.has_tag_name((ATOM, "name"))))
        .and_then(|n| n.text())
        .map(surname)
        .unwrap_or_default();
    validate(Work {
        provider: "arXiv".into(),
        title,
        year: year(field(ATOM, "published")),
        family,
        published_doi: doi(field(ARXIV, "doi")),
        ..Default::default()
    })
    .map(Some)
}

fn search(
    client: &mut impl Fetch,
    title: &str,
    family: &str,
    date: &str,
    deadline: Instant,
) -> Result<Option<Work>> {
    let suffix = format!(
        "?query.bibliographic={}&query.author={}&rows=4",
        encode(&format!("{title} {date}")),
        encode(family)
    );
    let bytes = client
        .fetch(Service::Crossref, &suffix, deadline)?
        .context("Search API unavailable")?;
    let data: Value = serde_json::from_slice(&bytes)?;
    let items = data["message"]["items"]
        .as_array()
        .context("Invalid works list")?;
    let mut result = None;
    for row in items {
        let candidate = crossref(row)?;
        if normalized(&candidate.title) == title && normalized(&candidate.family) == family {
            ensure!(result.is_none(), "Ambiguous title search");
            result = Some(candidate);
        }
    }
    Ok(result)
}

pub(super) fn lookup(
    client: &mut impl Fetch,
    q: &Query,
    retractions: bool,
    deadline: Instant,
) -> Result<Option<Work>> {
    let mut work = match q {
        Query::Doi(id) => {
            let cross = client.fetch(Service::Crossref, &format!("/{}", doi_path(id)), deadline);
            match cross {
                Ok(Some(bytes)) => {
                    let data: Value = serde_json::from_slice(&bytes)?;
                    let work = crossref(&data["message"])?;
                    ensure!(work.doi == *id, "Wrong Crossref DOI");
                    Some(work)
                }
                Ok(None) => return alex(client, id, deadline),
                Err(_) => {
                    return match alex(client, id, deadline)? {
                        Some(w) => Ok(Some(w)),
                        None => bail!("Crossref unavailable"),
                    };
                }
            }
        }
        Query::PubMed(id) => {
            let bytes = client
                .fetch(Service::PubMed, id, deadline)?
                .context("PubMed API unavailable")?;
            pubmed(id, &bytes)?
        }
        Query::Arxiv(id) => {
            let bytes = client
                .fetch(Service::Arxiv, &encode(id), deadline)?
                .context("arXiv API unavailable")?;
            atom(id, &bytes)?
        }
        Query::Citation {
            title,
            family,
            year,
        } => search(client, title, family, year, deadline)?,
    };
    if retractions
        && let Some(w) = &mut work
        && !w.retracted
    {
        // A second request uses only an identifier already declared locally.
        if let Query::Doi(id) = q
            && let Some(other) = alex(client, id, deadline)?
        {
            w.retracted = other.retracted;
            w.provider.push_str("+OpenAlex");
        }
    }
    Ok(work)
}
