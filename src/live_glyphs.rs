// SPDX-License-Identifier: GPL-3.0-or-later
//! Retain one vector outline per used symbol. A line that moves must be
//! rasterized at its new fractional position, even when all glyphs match.
use super::{Band, Layers, PageSource, Patch, Scene, delta, tiny_skia, usvg};
use std::{collections::BTreeMap, sync::Arc};

pub(super) type Outlines = BTreeMap<String, Arc<tiny_skia::Path>>;

struct Placement {
    path: Arc<tiny_skia::Path>,
    transform: tiny_skia::Transform,
}

struct TextPaint<'a> {
    previous: &'a Scene,
    source: &'a PageSource,
    options: &'a usvg::Options<'a>,
    outlines: Outlines,
    budget: usize,
    count: usize,
}

impl TextPaint<'_> {
    fn outline(&mut self, id: &str) -> Option<Arc<tiny_skia::Path>> {
        if let Some(path) = self.outlines.get(id) {
            return Some(path.clone());
        }
        // PageSource::update has already rejected changed symbol definitions.
        let path = if let Some(path) = self.previous.outlines.get(id) {
            path.clone()
        } else {
            let symbol = self.source.glyphs.get(id)?;
            let (_, shape) = symbol.split_once("overflow=\"visible\">")?;
            let shape = shape.strip_suffix("</symbol>")?;
            if !shape.starts_with("<path d=\"") || !shape.ends_with("/>") {
                return None;
            }
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1">{shape}</svg>"#
            );
            let tree = usvg::Tree::from_str(&svg, self.options).ok()?;
            let [usvg::Node::Path(node)] = tree.root().children() else {
                return None;
            };
            if !node.is_visible() || node.stroke().is_some() || !node.abs_transform().is_identity()
            {
                return None;
            }
            Arc::new(node.data().clone())
        };
        self.budget = self.budget.checked_sub(192 + path.points().len() * 12)?;
        self.outlines.insert(id.to_owned(), path.clone());
        Some(path)
    }

    fn line(&mut self, index: usize, glyphs: &mut Vec<Placement>) -> Option<Band> {
        let group = self.source.parts.get(index)?;
        let (xy, mut uses) = group.strip_prefix(delta::TRANSFORM)?.split_once(")\">")?;
        let (x, y) = xy.split_once(' ')?;
        let number = |s: &str| {
            let v = s.parse::<f32>().ok()?;
            (v.abs() < 100000.).then_some(v)
        };
        let scale = self.previous.width as f32 / self.previous.size.w;
        let origin = tiny_skia::Transform::from_scale(scale, scale).pre_concat(
            tiny_skia::Transform::from_row(1., 0., 0., -1., number(x)?, number(y)?),
        );
        let h = self.previous.height as usize;
        let mut band = h..0;
        while uses != "</g>" {
            self.count = self.count.checked_sub(1)?;
            let (id, rest) = uses.strip_prefix(delta::USE)?.split_once("\" x=\"")?;
            let (x, rest) = rest.split_once(delta::BLACK)?;
            uses = rest;
            let path = self.outline(id)?;
            let transform = origin.pre_translate(number(x)?, 0.);
            let b = path.bounds();
            if b.width() == 0. || b.height() == 0. {
                return None;
            }
            let top = transform.sy * b.bottom() + transform.ty;
            let bottom = transform.sy * b.top() + transform.ty;
            // Cover the control points as well as the ink. Keeping the
            // original pixel origin avoids any change in subpixel rounding.
            if !(top.abs() < 1e6 && bottom.abs() < 1e6) {
                return None;
            }
            band.start = band.start.min((top.floor() as usize).saturating_sub(4));
            band.end = band.end.max((bottom.ceil() as usize + 4).min(h));
            glyphs.push(Placement { path, transform });
        }
        (!band.is_empty()).then_some(band)
    }
}

// Keep absolute coordinates on both canvases. For large changes only,
// split the paint order at a clear row between glyph outlines. An overlap
// anywhere across the cut would make the two halves order-dependent.
fn seam(glyphs: &[Placement], dirty: &Band, stride: usize) -> Option<(usize, usize)> {
    if glyphs.len() < 160 || dirty.len() < 64 {
        return None;
    }
    let mut bottom = usize::MAX;
    let mut suffix = Vec::with_capacity(glyphs.len());
    for g in glyphs.iter().rev() {
        let top = g.transform.sy * g.path.bounds().bottom() + g.transform.ty;
        bottom = bottom.min((top.floor() as usize).saturating_sub(1));
        suffix.push(bottom);
    }
    let mut end = dirty.start + 1;
    let mut best = None;
    let n = glyphs.len();
    for (i, g) in glyphs[..n * 2 / 3].iter().enumerate() {
        let y = g.transform.sy * g.path.bounds().top() + g.transform.ty;
        end = end.max(y.ceil() as usize + 1);
        if end >= dirty.end || end * stride > 2 * 1024 * 1024 {
            break;
        }
        if i + 1 >= n / 3 && end <= suffix[n - i - 2] {
            best = Some((i + 1, end));
            if i + 1 >= n / 2 {
                break;
            }
        }
    }
    best
}

fn draw_glyphs(pixels: &mut tiny_skia::Pixmap, glyphs: &[Placement], rows: Band, stride: usize) {
    pixels.data_mut()[rows.start * stride..rows.end * stride].fill(255);
    // Only opaque black nonzero fills are accepted. Grayscale pixels
    // don't need an RGBA-to-BGRA pass.
    let mut black = tiny_skia::Paint::default();
    black.set_color_rgba8(0, 0, 0, 255);
    black.anti_alias = true;
    for g in glyphs {
        pixels.fill_path(
            &g.path,
            &black,
            tiny_skia::FillRule::Winding,
            g.transform,
            None,
        );
    }
}

impl PageSource {
    pub(super) fn text_patch(
        &self,
        previous: &Scene,
        old: &[Band],
        removed: Band,
        changed: Band,
        opt: &usvg::Options<'_>,
    ) -> Option<(Scene, Patch)> {
        let mut paint = TextPaint {
            previous,
            source: self,
            options: opt,
            outlines: Outlines::new(),
            budget: 256 * 1024,
            count: 4096,
        };
        let mut bands = Vec::with_capacity(self.parts.len());
        let mut glyphs = Vec::with_capacity(changed.len());
        bands.extend_from_slice(&old[..removed.start]);
        for i in changed.clone() {
            bands.push(paint.line(i, &mut glyphs)?);
        }
        bands.extend_from_slice(&old[removed.end..]);
        let h = previous.height as usize;
        let mut dirty = h..0;
        for b in old[removed].iter().chain(&bands[changed.clone()]) {
            dirty.start = dirty.start.min(b.start);
            dirty.end = dirty.end.max(b.end);
        }
        if dirty.is_empty() || dirty.len() * 4 >= h * 3 {
            return None;
        }
        let mut canvas_end = dirty.end;
        let body_len = glyphs.len();
        let mut prefix_end = body_len;
        for (i, ink) in bands.iter().enumerate() {
            if changed.contains(&i) || ink.start >= dirty.end || ink.end <= dirty.start {
                continue;
            }
            let part = &self.parts[i];
            if i == 0
                && part.starts_with("<path fill=\"#ffffff\" fill-rule=\"nonzero\" d=\"")
                && !part.contains("stroke")
            {
                continue;
            }
            let band = paint.line(i, &mut glyphs)?;
            canvas_end = canvas_end.max(band.end);
            if i < changed.start {
                prefix_end = glyphs.len()
            }
        }
        // Overlapping neighbors were appended in page order. Move those
        // that precede the edit back in front without sorting or copying.
        glyphs[..prefix_end].rotate_left(body_len);
        let width = previous.width;
        let bytes = width as usize * 4;
        let mut pixels = tiny_skia::Pixmap::new(width, canvas_end as u32)?;
        if glyphs.len() >= 160
            && rayon::current_num_threads() > 1
            && let Some((split, y)) = seam(&glyphs, &dirty, bytes)
            && let Some(mut top) = tiny_skia::Pixmap::new(width, y as u32)
        {
            let (first, rest) = glyphs.split_at(split);
            rayon::join(
                || draw_glyphs(&mut top, first, dirty.start..y, bytes),
                || draw_glyphs(&mut pixels, rest, y..dirty.end, bytes),
            );
            let range = dirty.start * bytes..y * bytes;
            pixels.data_mut()[range.clone()].copy_from_slice(&top.data()[range]);
        } else {
            draw_glyphs(&mut pixels, &glyphs, dirty.clone(), bytes);
        }
        Some((
            Scene {
                sheet: None,
                provisional: false,
                source: None,
                outlines: paint.outlines,
                layers: Layers::Indexed(bands),
                size: previous.size,
                width,
                height: previous.height,
            },
            (pixels.take(), dirty),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn work_splits_only_at_clear_rows_with_bounded_scratch() {
        let rect = tiny_skia::Rect::from_xywh(0., 0., 5., 8.).unwrap();
        let path = Arc::new(tiny_skia::PathBuilder::from_rect(rect));
        let group = |y| Placement {
            path: path.clone(),
            transform: tiny_skia::Transform::from_row(1., 0., 0., -1., 0., y),
        };
        let mut glyphs = (0..240)
            .map(|i| group(if i >= 120 { 204. } else { 152. }))
            .collect::<Vec<_>>();
        let area = 135..211;
        let (split, y) = seam(&glyphs, &area, 928 * 4).unwrap();
        assert_eq!(split, 120);
        assert!((153..196).contains(&y));
        assert!(seam(&glyphs[..120], &area, 928 * 4).is_none());
        assert!(seam(&glyphs, &area, 16384).is_none());
        glyphs[239] = group(150.);
        assert!(seam(&glyphs, &area, 928 * 4).is_none());
    }
}
