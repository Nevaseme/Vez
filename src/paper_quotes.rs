// SPDX-License-Identifier: GPL-3.0-or-later
//! A comparison with a transcribed number is distinct from locating its
//! excerpt in the cited edition. Batch requests by file, never by keystroke.
use super::paper_pdf;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};

fn checked_bounds(hit: &Value) -> Option<&Value> {
    let rect = hit["pdfBounds"].as_array()?;
    if rect.len() != 4
        || rect
            .iter()
            .any(|n| !n.as_f64().is_some_and(|v| (0.0..=1_000_000.).contains(&v)))
        || rect[0].as_f64()? >= rect[2].as_f64()?
        || rect[1].as_f64()? >= rect[3].as_f64()?
    {
        return None;
    }
    Some(&hit["pdfBounds"])
}

fn accept(item: &mut Value, result: &Value) -> &'static str {
    if result["page"] == item["evidence"]["page"] {
        match result["status"].as_str() {
            Some("found") => {
                if let Some(bounds) = checked_bounds(result) {
                    item["evidence"]["pdfBounds"] = bounds.clone();
                    return "found";
                }
            }
            Some("quote_not_in_pdf") => return "quote_not_in_pdf",
            Some("pdf_no_text_layer") => return "pdf_no_text_layer",
            Some("pdf_page_missing") => return "pdf_page_missing",
            Some("pdf_text_incomplete") => return "pdf_text_incomplete",
            _ => {}
        }
    }
    "pdf_unreadable"
}

pub(super) fn verify(
    root: &Path,
    items: &mut [Value],
    settings: &mut Value,
    options: &Value,
) -> Result<&'static str> {
    if !items
        .iter()
        .any(|r| matches!(r["kind"].as_str(), Some("citation" | "qualitative")))
    {
        return Ok("not_run");
    }
    let requested = options["pdfQuote"].as_bool();
    let available = requested != Some(false) && paper_pdf::available();
    ensure!(
        requested != Some(true) || available,
        "PDF quote verification requires vez-pdf and PDFium."
    );
    settings["pdfQuote"] = json!(available);
    let mut by_path = BTreeMap::<String, Vec<usize>>::new();
    let mut complete = true;
    for (i, item) in items.iter_mut().enumerate() {
        if !matches!(item["kind"].as_str(), Some("citation" | "qualitative")) {
            continue;
        }
        item["evidence"]["quoteStatus"] = json!("not_run");
        if item["state"] == "unverifiable" {
            complete = false;
            continue;
        }
        if !available {
            // Schema 1 continues to compare the transcribed numbers offline.
            // Never claim to have found the quote without a PDF text check.
            if item["anchor"].is_null() {
                item["state"] = json!("unverifiable");
                item["reason"] = json!("pdf_worker_unavailable");
            }
            continue;
        }
        if let Some(path) = item["evidence"]["path"].as_str() {
            by_path.entry(path.into()).or_default().push(i);
        }
    }
    if !available {
        return Ok("not_run");
    }
    let deadline = Instant::now() + Duration::from_secs(45);
    for (key, indices) in by_path {
        let mut queries = Vec::new();
        for &i in &indices {
            let proof = &items[i]["evidence"];
            queries.push(json!({"page":proof["page"],"quote":proof["quote"]}));
        }
        let time = deadline.saturating_duration_since(Instant::now());
        let response = if time.is_zero() {
            Value::Null
        } else {
            paper_pdf::quotes(&root.join(key), &json!({"requests":queries}), time)
                .unwrap_or_default()
        };
        for (j, i) in indices.into_iter().enumerate() {
            let item = &mut items[i];
            let status = accept(item, &response["results"][j]);
            item["evidence"]["quoteStatus"] = json!(status);
            if status != "found" {
                item["state"] = json!("unverifiable");
                item["reason"] = json!(status);
                if status != "quote_not_in_pdf" {
                    complete = false;
                }
            }
        }
    }
    Ok(if complete { "checked" } else { "unverifiable" })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_accept_valid_bounds_for_the_requested_page() {
        let mut item = json!({"evidence":{"page":2}});
        for bounds in [
            json!([]),
            json!([1, 2, 0, 3]),
            json!([1, 2, 3, -1]),
            json!([1, 2, 3, "4"]),
        ] {
            assert_eq!(
                accept(
                    &mut item,
                    &json!({"status":"found","page":2,"pdfBounds":bounds})
                ),
                "pdf_unreadable"
            );
        }
        let mut hit = json!({"status":"found","page":3,"pdfBounds":[1,2,3,4]});
        assert_eq!(accept(&mut item, &hit), "pdf_unreadable");
        assert!(item["evidence"]["pdfBounds"].is_null());
        hit["page"] = json!(2);
        assert_eq!(accept(&mut item, &hit), "found");
        assert_eq!(item["evidence"]["pdfBounds"], json!([1, 2, 3, 4]));
    }
}
