// SPDX-License-Identifier: GPL-3.0-or-later
//! Conservative layout checks. Small thumbnails suffice for the blank-page
//! pass. Only candidate glyphs in neighboring grid cells need comparisons.
use crate::pdf_engine::{Bounds, Document, Page};
use anyhow::{Result, ensure};
use std::collections::HashMap;

#[path = "pdf_locations.rs"]
mod locations;
struct Issue {
    code: &'static str,
    message: &'static str,
    bounds: Bounds,
}

fn page_issues(page: &Page<'_>, capture: Option<&mut locations::Capture>) -> Result<Vec<Issue>> {
    let (w, h) = (page.width as f64, page.height as f64);
    let thumb = page.render(144, 192, 0, 192, false)?;
    let ink = thumb[16 * 144 * 4..176 * 144 * 4]
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[..3].iter().any(|v| *v < 247));
    let details = if ink || capture.is_some() {
        inspect_page(page, capture)?
    } else {
        Vec::new()
    };
    let issues = if ink {
        details
    } else {
        vec![Issue {
            code: "VEZ_BLANK_PAGE",
            message: "possibly blank",
            bounds: [0., 0., w, h],
        }]
    };
    Ok(issues)
}

pub(crate) fn summary(page: &Page<'_>) -> Result<String> {
    Ok(page_issues(page, None)?
        .iter()
        .map(|issue| issue.message)
        .collect::<Vec<_>>()
        .join(", "))
}

fn visit(doc: &Document<'_>, mut accept: impl FnMut(usize, [f64; 2], Vec<Issue>)) -> Result<()> {
    ensure!(doc.count <= 4096, "Too many pages for layout inspection");
    for i in 0..doc.count {
        let page = doc.page(i)?;
        accept(
            i + 1,
            [page.width as f64, page.height as f64],
            page_issues(&page, None)?,
        );
    }
    Ok(())
}

/// Preserve the compact wire format used by the interactive reader.
pub fn inspect(doc: &Document<'_>) -> Result<Vec<u8>> {
    let mut findings = Vec::new();
    visit(doc, |page, _, issues| {
        if !issues.is_empty() {
            findings.push((
                page,
                issues
                    .iter()
                    .map(|issue| issue.message)
                    .collect::<Vec<_>>()
                    .join(", "),
            ));
        }
    })?;
    Ok(serde_json::to_vec(&findings)?)
}

/// Coordinates are PDF points from the top left. For a repeated issue,
/// report the first region as a navigation hint, never the entire text.
pub fn manuscript(
    doc: &Document<'_>,
    outline: Vec<serde_json::Value>,
) -> Result<serde_json::Value> {
    use serde_json::json;
    ensure!(doc.count <= 4096, "Too many pages for layout inspection");
    let mut sizes = Vec::with_capacity(doc.count);
    let mut findings = Vec::new();
    let mut capture = locations::Capture::new(outline);
    let mut quality = crate::pdf_engine::quality::Scan::default();
    for page in 1..=doc.count {
        let sheet = doc.page(page - 1)?;
        let size = [sheet.width as f64, sheet.height as f64];
        let issues = page_issues(&sheet, Some(&mut capture))?;
        capture.finish_page(page, &sheet);
        quality.page(&sheet, page)?;
        sizes.push(size);
        for Issue {
            code,
            message,
            bounds: [l, b, r, t],
        } in issues
        {
            findings.push(json!({"page":page, "code":code,"message":message,
                "bounds":[l,size[1]-t,r,size[1]-b]}));
        }
    }
    Ok(
        json!({"pages":doc.count,"pageSizes":sizes,"issues":findings,
        "images":quality.images,"fonts":quality.fonts,"bookmarks":capture.bookmarks,"links":capture.links,"truncated":capture.truncated}),
    )
}

fn overlap([l, b, r, t]: Bounds, [x, y, u, v]: Bounds) -> bool {
    let shorter = (t - b).min(v - y);
    (y - b).abs() >= 0.45 * shorter
        && r.min(u) - l.max(x) > 0.42 * (r - l).min(u - x)
        && t.min(v) - b.max(y) > 0.8f64.max(0.14 * shorter)
}

fn inspect_page(page: &Page<'_>, capture: Option<&mut locations::Capture>) -> Result<Vec<Issue>> {
    let (w, h) = (page.width as f64, page.height as f64);
    let (mut clipped, mut collision, mut below) = (None, None, 0);
    let mut rows = HashMap::<i32, usize>::new();
    let mut cells = HashMap::<(i32, i32), Vec<Bounds>>::new();
    let (budget, mut glyphs) = match capture {
        Some(c) => (Some(&mut c.remaining), Some(&mut c.glyphs)),
        None => (None, None),
    };
    let strict = budget.is_some();
    let loaded = page.read_glyphs(true, budget, |ch, rect, sz| {
        let [l, b, r, t] = rect;
        if ch <= 32 || ch == 0x3000 || r <= l || t <= b {
            return;
        }
        if let Some(glyphs) = &mut glyphs
            && let Some(c) = char::from_u32(ch).filter(|c| c.is_alphanumeric())
        {
            glyphs.push((c, ((l + r) * 0.5) as f32, (h - (b + t) * 0.5) as f32));
        }
        if l < -0.7 || r > w + 0.7 || b < -0.7 || t > h + 0.7 {
            clipped.get_or_insert(rect);
        }
        if r - l < 2.
            || !(3.0..=72.0).contains(&(t - b))
            || b < 0.
            || t > h
            || w > 50000.
            || h > 50000.
        {
            return;
        }
        *rows.entry((b / 3.) as i32).or_default() += 1;
        if sz >= 12. {
            below += 1;
        }
        if collision.is_some() || l < 0. || r > w || r - l > 72. {
            return;
        }
        let (x, y) = ((l / 24.) as i32, (b / 24.) as i32);
        for j in (y - 3).max(0)..=(t / 24.) as i32 {
            for k in (x - 3).max(0)..=(r / 24.) as i32 {
                if let Some(group) = cells.get(&(k, j))
                    && group.iter().any(|&g| overlap(g, rect))
                {
                    collision = Some(rect);
                    return;
                }
            }
        }
        let group = cells.entry((x, y)).or_default();
        if group.len() < 48 {
            group.push(rect);
        }
    });
    if !loaded {
        ensure!(!strict, "Invalid or excessive page content");
        return Ok(Vec::new());
    }
    let (mut image, mut rules, mut rule) = (None, 0, None);
    page.objects(50000, |kind, bounds| {
        let [l, b, r, t] = bounds.map(f64::from);
        if r - l >= w * 0.99 && t - b >= h * 0.99
            || l >= w * 0.03 && r <= w * 0.97 && b >= h * 0.03 && t <= h * 0.97
        {
            return true;
        }
        if kind == 2 && r - l > w * 0.25 && t - b < 3. {
            rule.get_or_insert([l, b, r, t]);
            rules += 1;
        }
        if kind != 2 && r - l > w * 0.08 && t - b > h * 0.03 {
            image.get_or_insert([l, b, r, t]);
        }
        true
    });
    let mut labels = Vec::new();
    if let Some(bounds) = image {
        labels.push(Issue {
            code: "VEZ_IMAGE_EDGE",
            message: "check image near page edge",
            bounds,
        });
    }
    if rules >= 2
        && let Some(bounds) = rule
    {
        labels.push(Issue {
            code: "VEZ_TABLE_EDGE",
            message: "check table rules near page edge",
            bounds,
        });
    }
    if let Some(bounds) = clipped {
        labels.push(Issue {
            code: "VEZ_TEXT_CLIPPED",
            message: "text outside page",
            bounds,
        });
    }
    if let Some(bounds) = collision {
        labels.push(Issue {
            code: "VEZ_TEXT_OVERLAP",
            message: "possible text overlap",
            bounds,
        });
    }
    if below >= 3
        && rows.len() > 2
        && let Some(last) = rows.keys().filter(|&&y| (y * 3) as f64 > h * 0.07).min()
        && ((last * 3) as f64) < h * 0.18
        && (3..52).contains(&rows[last])
    {
        labels.push(Issue {
            code: "VEZ_HEADING_AT_END",
            message: "check heading at page end",
            bounds: [0., 0.07 * h, w, 0.18 * h],
        });
    }
    Ok(labels)
}

#[test]
fn overlap_distinguishes_adjacent_text_and_crossing_lines() {
    let glyph = [10., 20., 18., 30.];
    assert!(overlap(glyph, [11., 26., 19., 36.]));
    assert!(!overlap(glyph, [11., 31., 19., 41.]));
    assert!(!overlap(glyph, [17., 20., 25., 30.]));
    assert!(!overlap(glyph, glyph));
}
