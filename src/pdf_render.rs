// SPDX-License-Identifier: GPL-3.0-or-later
//! Encode one bounded bitmap at a time in the isolated worker. The parent
//! owns the staging directory and publishes only after the PDF stamp check.
use crate::pdf_engine::Document;
use anyhow::{Context, Result, ensure};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{BufWriter, Write},
    path::Path,
};

fn outline(pixels: &mut [u8], width: usize, height: usize, [l, t, r, b]: [usize; 4]) {
    let (r, b) = (r.min(width), b.min(height));
    if l >= r || t >= b {
        return;
    }
    let mut mark = |x: usize, y: usize| {
        let offset = (y * width + x) * 4;
        pixels[offset..offset + 4].copy_from_slice(&[226, 32, 36, 255]);
    };
    for inset in 0..3.min((r - l).div_ceil(2)).min((b - t).div_ceil(2)) {
        for x in l..r {
            mark(x, t + inset);
            mark(x, b - inset - 1);
        }
        for y in t..b {
            mark(l + inset, y);
            mark(r - inset - 1, y);
        }
    }
}

pub(crate) fn write(doc: &Document<'_>, request: &Value) -> Result<Value> {
    let dir = Path::new(
        request["stage"]
            .as_str()
            .context("Missing staging directory")?,
    );
    let pages = request["pages"]
        .as_array()
        .context("Expected page numbers")?;
    let dpi = request["dpi"].as_u64().context("Expected a resolution")?;
    ensure!(
        dir.is_absolute()
            && dir.is_dir()
            && (1..=32).contains(&pages.len())
            && (72..=300).contains(&dpi),
        "Invalid render request"
    );
    let scale = dpi as f64 / 72.;
    let px = |pt: f64| (pt * scale).round() as usize;
    let crop: Option<[f64; 4]> = serde_json::from_value(request["crop"].clone())?;
    let mut images = Vec::new();
    let mut seen = BTreeSet::new();
    let mut remaining = 128 << 20;
    for value in pages {
        let n = value
            .as_u64()
            .filter(|n| (1..=doc.count as u64).contains(n))
            .context("Page out of range")? as usize;
        ensure!(seen.insert(n), "Repeated page");
        let page = doc.page(n - 1)?;
        let (w, h) = (page.width as f64, page.height as f64);
        let rect @ [l, t, r, b] = crop.unwrap_or([0., 0., w, h]);
        ensure!(
            l >= 0. && t >= 0. && l < r && t < b && r <= w && b <= h,
            "Crop outside page {n}"
        );
        let bounds @ [left, top, right, bottom] = rect.map(px);
        let (width, height) = (right - left, bottom - top);
        ensure!(
            width > 0
                && height > 0
                && width <= 3072
                && height <= 16384
                && width * height <= remaining,
            "Render exceeds bitmap budget"
        );
        remaining -= width * height;
        let mut pixels = page.render_region(px(w), px(h), bounds, true)?;
        for rgba in pixels.as_chunks_mut::<4>().0 {
            rgba.swap(0, 2);
        }
        if let Some(guides) = request["guides"][n.to_string()].as_array() {
            ensure!(guides.len() <= 128, "Too many rectangles");
            for guide in guides {
                let [x, y, u, v]: [f64; 4] = serde_json::from_value(guide.clone())?;
                outline(
                    &mut pixels,
                    width,
                    height,
                    [px(x - l), px(y - t), px(u - l), px(v - t)],
                );
            }
        }
        let mut file = BufWriter::new(File::create_new(dir.join(format!("page-{n:04}.png")))?);
        PngEncoder::new(&mut file).write_image(
            &pixels,
            width as u32,
            height as u32,
            ExtendedColorType::Rgba8,
        )?;
        file.flush()?;
        images.push(json!({"page":n,"width":width,"height":height}));
    }
    Ok(json!({"pages":doc.count,"dpi":dpi,"images":images}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guide_is_clipped_and_leaves_interior_intact() {
        let mut data = vec![255; 10 * 10 * 4];
        outline(&mut data, 10, 10, [1, 0, usize::MAX, 10]);
        assert_eq!(&data[..4], &[255; 4]);
        assert_eq!(&data[4..8], &[226, 32, 36, 255]);
        assert_eq!(&data[55 * 4..56 * 4], &[255; 4]);
        assert_eq!(&data[99 * 4..], &[226, 32, 36, 255]);
    }
}
