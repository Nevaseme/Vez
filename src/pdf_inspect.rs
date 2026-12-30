// SPDX-License-Identifier: GPL-3.0-or-later
//! Conservative layout checks. Small thumbnails suffice for the blank-page
//! pass. Only candidate glyphs in neighboring grid cells need comparisons.
use crate::pdf_engine::{Bounds, Document, Page};
use anyhow::{Result, ensure};
use std::collections::HashMap;

pub fn inspect(doc: &Document<'_>) -> Result<Vec<u8>> {
    ensure!(doc.count <= 4096, "Too many pages for layout inspection");
    let mut findings = Vec::new();
    for i in 0..doc.count {
        let page = doc.page(i)?;
        let thumb = page.render(144, 192, 0, 192, false)?;
        let ink = thumb[16 * 144 * 4..176 * 144 * 4]
            .chunks_exact(4)
            .any(|p| p[..3].iter().any(|v| *v < 247));
        let issues = if ink {
            inspect_page(&page)
        } else {
            String::from("possibly blank")
        };
        if !issues.is_empty() {
            findings.push((i + 1, issues));
        }
    }
    Ok(serde_json::to_vec(&findings)?)
}

fn overlap([l, b, r, t]: Bounds, [x, y, u, v]: Bounds) -> bool {
    let shorter = (t - b).min(v - y);
    (y - b).abs() >= 0.45 * shorter
        && r.min(u) - l.max(x) > 0.42 * (r - l).min(u - x)
        && t.min(v) - b.max(y) > 0.8f64.max(0.14 * shorter)
}

fn inspect_page(page: &Page<'_>) -> String {
    let (w, h) = (page.width as f64, page.height as f64);
    let (mut clipped, mut collision, mut below) = (false, false, 0);
    let mut rows = HashMap::<i32, usize>::new();
    let mut cells = HashMap::<(i32, i32), Vec<Bounds>>::new();
    let loaded = page.glyphs(true, |ch, rect, sz| {
        let [l, b, r, t] = rect;
        if ch <= 32 || ch == 0x3000 || r <= l || t <= b {
            return;
        }
        clipped |= l < -0.7 || r > w + 0.7 || b < -0.7 || t > h + 0.7;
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
        if collision || l < 0. || r > w || r - l > 72. {
            return;
        }
        let (x, y) = ((l / 24.) as i32, (b / 24.) as i32);
        for j in (y - 3).max(0)..=(t / 24.) as i32 {
            for k in (x - 3).max(0)..=(r / 24.) as i32 {
                if let Some(group) = cells.get(&(k, j))
                    && group.iter().any(|&g| overlap(g, rect))
                {
                    collision = true;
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
        return String::new();
    }
    let (mut image, mut rules) = (false, 0);
    page.objects(50000, |kind, bounds| {
        let [l, b, r, t] = bounds.map(f64::from);
        if r - l >= w * 0.99 && t - b >= h * 0.99
            || l >= w * 0.03 && r <= w * 0.97 && b >= h * 0.03 && t <= h * 0.97
        {
            return true;
        }
        if kind == 2 && r - l > w * 0.25 && t - b < 3. {
            rules += 1;
        }
        if kind != 2 && r - l > w * 0.08 && t - b > h * 0.03 {
            image = true;
        }
        true
    });
    let mut labels = Vec::new();
    if image {
        labels.push("check image near page edge");
    }
    if rules >= 2 {
        labels.push("check table rules near page edge");
    }
    if clipped {
        labels.push("text outside page");
    }
    if collision {
        labels.push("possible text overlap");
    }
    if below >= 3
        && rows.len() > 2
        && let Some(last) = rows.keys().filter(|&&y| (y * 3) as f64 > h * 0.07).min()
        && ((last * 3) as f64) < h * 0.18
        && (3..52).contains(&rows[last])
    {
        labels.push("check heading at page end");
    }
    labels.join(", ")
}

#[test]
fn overlap_distinguishes_adjacent_text_and_crossing_lines() {
    let glyph = [10., 20., 18., 30.];
    assert!(overlap(glyph, [11., 26., 19., 36.]));
    assert!(!overlap(glyph, [11., 31., 19., 41.]));
    assert!(!overlap(glyph, [17., 20., 25., 30.]));
    assert!(!overlap(glyph, glyph));
}
