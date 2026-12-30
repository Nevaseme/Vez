// SPDX-License-Identifier: GPL-3.0-or-later
//! Page numbers are zero-based here and one-based on the preview socket.
use anyhow::{Context as _, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use resvg::{tiny_skia, usvg};
use std::collections::BTreeMap;
use std::sync::Arc;
#[cfg(test)]
use std::time::{Duration, Instant};

#[path = "live_delta.rs"]
pub mod delta;
#[path = "live_glyphs.rs"]
mod glyphs;

pub const GAP: f32 = 10.;
pub const MAX_PAGES: usize = 100_000;
pub const MAX_CACHE: usize = 36 * 1024 * 1024;

/// Tinymist 0.15 sends a render delta even for cursor-only source lookups.
/// Recognize only the single-layout, paged tsvr v0 format. Treat the page
/// fingerprints and sizes as opaque bytes until a page is requested.
#[derive(Default)]
pub struct FrameHistory {
    pages: Vec<u8>,
    preferred: Option<usize>,
    single: bool,
}

impl FrameHistory {
    pub fn preferred(&self) -> Option<usize> {
        self.preferred
    }

    pub fn only_one(&self) -> bool {
        self.single
    }
    fn record(&mut self, pages: &[u8], empty: bool) -> bool {
        self.single = false;
        self.preferred = None;
        if self.pages == pages {
            return empty;
        }
        // Use a matching page table only as a scheduling hint. A hint never
        // exempts any visible page from validation after a document change.
        if self.pages.len() == pages.len() {
            let mut changed = self
                .pages
                .chunks_exact(24)
                .zip(pages.chunks_exact(24))
                .enumerate()
                .filter(|(_, (before, after))| before != after);
            if let Some((index, (before, after))) = changed.next() {
                self.preferred = Some(index);
                self.single = before[16..] == after[16..] && changed.next().is_none();
            }
        }
        self.pages.clear();
        self.pages.extend_from_slice(pages);
        false
    }

    fn layout_body(body: &[u8]) -> Option<(&[u8], bool)> {
        // Fixed trailer for one layout with five module metadata entries.
        // Each page contains a 16-byte fingerprint and two 32-bit dimensions.
        const TRAILER: usize = 132;
        let split = body.len().checked_sub(TRAILER)?;
        let (head, tail) = body.split_at(split);
        let words: [i32; TRAILER / 4] = std::array::from_fn(|i| {
            let start = i * 4;
            i32::from_le_bytes([
                tail[start],
                tail[start + 1],
                tail[start + 2],
                tail[start + 3],
            ])
        });
        const TSVR: i32 = i32::from_le_bytes(*b"tsvr");
        #[rustfmt::skip]
        let [
            0, 0, page_offset, count @ 1..=4096, 0, 1, -24, 0, region_offset, 1, -24, 1, -20, 1,
            3, gc_offset, gc @ 0..=65536, 5, _, fonts, 6, _, glyphs, 4, _, vectors, 7, -60, 0,
            TSVR, 0, -68, 5,
        ] = words else { return None };
        if page_offset != -(count * 24 + 8) || region_offset != page_offset - 32 {
            return None;
        }
        let (items, pages) = head.split_at(head.len().checked_sub(count as usize * 24)?);
        // After an edit the next cursor lookup may only retire old vector
        // IDs. No live page changed if the entire page table still matches.
        let retired = gc as usize * 16;
        let empty = items.len() == retired + 32
            && gc_offset == page_offset - 84 - retired as i32
            && items[retired..retired + 24] == [0; 24]
            && [fonts, glyphs, vectors] == [0; 3];
        Some((pages, empty))
    }
}

#[path = "live_layout.rs"]
mod layout;
pub use layout::*;

const MAX_SVG: usize = 512 * 1024;
const SCENE_BUDGET: usize = 2 * 1024 * 1024;
const XLINK: &str = "http://www.w3.org/1999/xlink";

// Typst exports self-contained groups followed by a dictionary of glyph paths.
// Only index this subset. CSS, nested viewports, ids outside the dictionary or
// references between groups would invalidate the independence of the pieces.
#[derive(Clone)]
struct PageSource {
    header: String,
    unit_viewbox: bool,
    parts: Vec<Arc<str>>,
    glyphs: Arc<BTreeMap<String, String>>,
}

impl PageSource {
    fn read(doc: &usvg::roxmltree::Document<'_>) -> Option<Self> {
        let root = doc.root_element();
        let text = doc.input_text();
        if !root.has_tag_name("svg")
            || root
                .attributes()
                .any(|a| !matches!(a.name(), "viewBox" | "width" | "height"))
            || !root.attribute("width")?.ends_with("pt")
            || !root.attribute("height")?.ends_with("pt")
            || text.contains("<!")
        {
            return None;
        }
        let defs = root.last_element_child()?;
        if !defs.has_tag_name("defs") || defs.attributes().len() != 0 {
            return None;
        }
        let mut glyphs = BTreeMap::new();
        for glyph in defs.children().filter(|n| n.is_element()) {
            let id = glyph.attribute("id")?;
            let path = glyph.first_element_child()?;
            if !glyph.has_tag_name("symbol")
                || glyph.attribute("overflow") != Some("visible")
                || glyph.attributes().len() != 2
                || !id.starts_with('g')
                || id.len() > 65
                || !id.bytes().all(|b| b.is_ascii_alphanumeric())
                || !path.has_tag_name("path")
                || path.attribute("d").is_none()
                || path.attributes().len() != 1
                || path.has_children()
                || path.next_sibling().is_some()
                || glyphs
                    .insert(id.to_owned(), text.get(glyph.range())?.to_owned())
                    .is_some()
            {
                return None;
            }
        }
        let mut parts = Vec::new();
        for group in root
            .children()
            .filter(|n| n.is_element())
            .take_while(|n| *n != defs)
        {
            // usvg emits at most one root node for each path or group.
            if !matches!(group.tag_name().name(), "path" | "g") {
                return None;
            }
            for n in group.descendants().filter(|n| n.is_element()) {
                match n.tag_name().name() {
                    "g" | "path" => {}
                    "use" => {
                        if !glyphs.contains_key(n.attribute((XLINK, "href"))?.strip_prefix('#')?) {
                            return None;
                        }
                    }
                    _ => return None,
                }
                for a in n.attributes() {
                    match a.name() {
                        "href" if n.has_tag_name("use") && a.namespace() == Some(XLINK) => {}
                        "fill" | "stroke" if a.value().starts_with('#') || a.value() == "none" => {}
                        "d" | "x" | "y" | "transform" | "fill-rule" | "fill-opacity"
                        | "stroke-width" | "stroke-linecap" | "stroke-linejoin"
                        | "stroke-miterlimit" | "stroke-opacity" => {}
                        _ => return None,
                    }
                }
            }
            parts.push(Arc::from(text.get(group.range())?));
        }
        let header = text
            .get(root.range().start..root.first_element_child()?.range().start)?
            .to_owned();
        // The simple glyph renderer uses page coordinates directly.
        // Leave other viewBox transforms to the full SVG renderer.
        let w = root.attribute("width")?.strip_suffix("pt")?;
        let h = root.attribute("height")?.strip_suffix("pt")?;
        let unit_viewbox = root
            .attribute("viewBox")
            .is_some_and(|v| v.split_ascii_whitespace().eq(["0", "0", w, h]));
        Some(Self {
            header,
            unit_viewbox,
            parts,
            glyphs: Arc::new(glyphs),
        })
    }

    // Only the requested top-level groups and the glyphs they use are parsed.
    // A one-to-one mapping is required to preserve paint order and bounds.
    fn subset(
        &self,
        doc: Option<&usvg::roxmltree::Document<'_>>,
        opt: &usvg::Options<'_>,
        size: PageSize,
        ids: &[usize],
    ) -> Option<Vec<usvg::Node>> {
        if ids.is_empty() {
            return Some(Vec::new());
        }
        let mut subset = self.header.clone();
        for &i in ids {
            subset.push_str(self.parts.get(i)?);
        }
        // Socket patches already have a checked index. In that case only
        // parse the fragments we need, including any overlapping ink.
        let fragment;
        let parsed;
        let (doc, subset_only) = if let Some(doc) = doc {
            (doc, false)
        } else {
            fragment = format!("{subset}</svg>");
            parsed = usvg::roxmltree::Document::parse(&fragment).ok()?;
            (&parsed, true)
        };
        subset.push_str("<defs>");
        let mut used = std::collections::BTreeSet::new();
        let mut wanted = ids.iter().copied().peekable();
        for (i, part) in doc
            .root_element()
            .children()
            .filter(|n| n.is_element())
            .enumerate()
        {
            if wanted.peek().is_none() {
                break;
            }
            if !subset_only && wanted.next_if_eq(&i).is_none() {
                continue;
            }
            for n in part.descendants().filter(|n| n.has_tag_name("use")) {
                let id = n.attribute((XLINK, "href"))?.strip_prefix('#')?;
                if used.insert(id) {
                    subset.push_str(self.glyphs.get(id)?);
                }
            }
        }
        subset.push_str("</defs></svg>");
        let tree = usvg::Tree::from_str(&subset, opt).ok()?;
        let nodes = tree.root().children();
        if nodes.len() != ids.len()
            || tree.size().width() != size.w
            || tree.size().height() != size.h
        {
            return None;
        }
        Some(nodes.to_vec())
    }

    fn update(
        &self,
        doc: Option<&usvg::roxmltree::Document<'_>>,
        previous: &Scene,
        opt: &usvg::Options<'_>,
    ) -> Option<(Scene, Patch)> {
        let old = previous.source.as_ref()?;
        if self.header != old.header
            || (!Arc::ptr_eq(&self.glyphs, &old.glyphs)
                && self
                    .glyphs
                    .iter()
                    .any(|(id, value)| old.glyphs.get(id).is_some_and(|v| v != value)))
        {
            return None;
        }
        let prefix = self
            .parts
            .iter()
            .zip(&old.parts)
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = self.parts[prefix..]
            .iter()
            .rev()
            .zip(old.parts[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let changed = prefix..self.parts.len() - suffix;
        let old_range = prefix..old.parts.len() - suffix;
        let limit = match &previous.layers {
            Layers::Parsed(_) => 32,
            Layers::Indexed(_) => 256,
        };
        if changed.len() > limit || old_range.len() > limit {
            return None;
        }
        if self.unit_viewbox
            && let Layers::Indexed(bands) = &previous.layers
            && let Some(result) =
                self.text_patch(previous, bands, old_range.clone(), changed.clone(), opt)
        {
            return Some(result);
        }
        let ids = changed.clone().collect::<Vec<_>>();
        let nodes = self.subset(doc, opt, previous.size, &ids)?;
        let mut budget = SCENE_BUDGET;
        if !reusable(&nodes, &mut budget, 0) {
            return None;
        }
        let mut current = Scene {
            sheet: None,
            provisional: false,
            outlines: Default::default(),
            source: None,
            size: previous.size,
            width: previous.width,
            height: previous.height,
            layers: Layers::Parsed(Vec::new()),
        };
        let patch = match &previous.layers {
            Layers::Parsed(old) => {
                let mut layers = Vec::with_capacity(self.parts.len());
                layers.extend_from_slice(&old[..prefix]);
                layers.extend(nodes.into_iter().map(Arc::new));
                layers.extend_from_slice(&old[old_range.end..]);
                if !layers[..prefix]
                    .iter()
                    .chain(&layers[changed.end..])
                    .all(|n| reusable(std::slice::from_ref(n.as_ref()), &mut budget, 0))
                {
                    return None;
                }
                current.layers = Layers::Parsed(layers);
                redraw(previous, &current)?
            }
            Layers::Indexed(old) => {
                // Keep only vertical bounds for dense pages. Erase the union of
                // the old and new ink, including groups that disappeared.
                let h = previous.height as usize;
                let scale = previous.width as f32 / previous.size.w;
                let mut bands = Vec::with_capacity(self.parts.len());
                bands.extend_from_slice(&old[..prefix]);
                bands.extend(nodes.iter().map(|n| rows(n, scale, h)));
                bands.extend_from_slice(&old[old_range.end..]);
                let mut dirty = Band { start: h, end: 0 };
                for ink in old[old_range].iter().chain(&bands[changed.clone()]) {
                    dirty.start = dirty.start.min(ink.start);
                    dirty.end = dirty.end.max(ink.end);
                }
                if dirty.len() * 4 >= h * 3 {
                    return None;
                }
                let neighbors = bands
                    .iter()
                    .enumerate()
                    .filter_map(|(i, ink)| {
                        (!changed.contains(&i) && ink.end > dirty.start && ink.start < dirty.end)
                            .then_some(i)
                    })
                    .take(33)
                    .collect::<Vec<_>>();
                if neighbors.len() > 32 {
                    return None;
                }
                let extra = self.subset(doc, opt, previous.size, &neighbors)?;
                if !reusable(&extra, &mut budget, 0) {
                    return None;
                }
                let mut paint = ids
                    .into_iter()
                    .zip(nodes.iter())
                    .chain(neighbors.into_iter().zip(extra.iter()))
                    .collect::<Vec<_>>();
                paint.sort_unstable_by_key(|(i, _)| *i);
                current.layers = Layers::Indexed(bands);
                draw_rows(&current, dirty, paint)?
            }
        };
        Some((current, patch))
    }
}

type Band = std::ops::Range<usize>;
type Patch = (Vec<u8>, Band);

enum Layers {
    Parsed(Vec<Arc<usvg::Node>>),
    Indexed(Vec<Band>),
}

pub struct Scene {
    pub sheet: Option<Arc<delta::Sheet>>,
    pub provisional: bool,
    outlines: glyphs::Outlines,
    layers: Layers,
    source: Option<PageSource>,
    size: PageSize,
    width: u32,
    height: u32,
}

fn reusable(nodes: &[usvg::Node], budget: &mut usize, depth: usize) -> bool {
    if depth > 32 {
        return false;
    }
    for n in nodes {
        let Some(left) = budget.checked_sub(512) else {
            return false;
        };
        *budget = left;
        match n {
            usvg::Node::Group(g) if !g.should_isolate() => {
                if !reusable(g.children(), budget, depth + 1) {
                    return false;
                }
            }
            usvg::Node::Path(p) => {
                let solid = |paint: &usvg::Paint| matches!(paint, usvg::Paint::Color(_));
                if p.fill().is_some_and(|f| !solid(f.paint()))
                    || p.stroke()
                        .is_some_and(|s| !solid(s.paint()) || s.dasharray().is_some())
                {
                    return false;
                }
                let Some(left) = budget.checked_sub(p.data().points().len().saturating_mul(12))
                else {
                    return false;
                };
                *budget = left;
            }
            _ => return false,
        }
    }
    true
}

// Compare resolved paths, not SVG ids. Identical <use> references can point
// at new glyphs after a font or a definition changes.
fn same(a: &usvg::Node, b: &usvg::Node) -> bool {
    use usvg::Node::*;
    match (a, b) {
        (Group(a), Group(b)) => {
            a.transform() == b.transform()
                && a.children().len() == b.children().len()
                && a.children()
                    .iter()
                    .zip(b.children())
                    .all(|(x, y)| same(x, y))
        }
        (Path(a), Path(b)) => {
            a.is_visible() == b.is_visible()
                && a.paint_order() == b.paint_order()
                && a.rendering_mode() == b.rendering_mode()
                && a.fill().map(|f| (f.paint(), f.opacity(), f.rule()))
                    == b.fill().map(|f| (f.paint(), f.opacity(), f.rule()))
                && a.stroke()
                    .map(|s| (s.paint(), s.opacity(), s.to_tiny_skia()))
                    == b.stroke()
                        .map(|s| (s.paint(), s.opacity(), s.to_tiny_skia()))
                && a.data() == b.data()
        }
        _ => false,
    }
}

// Non-isolated groups draw directly into the page. A conservative band
// includes both old and new ink, stroke extents and an antialiasing margin.
fn rows(node: &usvg::Node, scale: f32, height: usize) -> std::ops::Range<usize> {
    let b = node.abs_stroke_bounding_box();
    let top = ((b.top() * scale).floor() as usize).saturating_sub(3);
    let end = ((b.bottom() * scale).ceil() as usize).saturating_add(3);
    top.min(height)..end.min(height)
}

// The scan converter tests control points against the canvas when choosing
// its clipping algorithm. Its output can change even if the visible ink fits.
// Keep the full canvas for strokes, rotation, skew and unusual transforms.
fn canvas_rows(node: &usvg::Node, scale: f32, height: usize) -> usize {
    match node {
        usvg::Node::Group(group) => group
            .children()
            .iter()
            .map(|child| canvas_rows(child, scale, height))
            .max()
            .unwrap_or(0),
        usvg::Node::Path(path) if path.stroke().is_none() => {
            let t = path.abs_transform();
            if t.kx != 0. || t.ky != 0. {
                return height;
            }
            let bounds = path.data().bounds();
            let y = if t.sy < 0. {
                bounds.top()
            } else {
                bounds.bottom()
            };
            let scaled = y * t.sy * scale;
            let offset = t.ty * scale;
            if !(scaled.abs() < 1e6 && offset.abs() < 1e6) {
                return height;
            }
            ((scaled + offset).ceil() as usize)
                .saturating_add(4)
                .min(height)
        }
        _ => height,
    }
}

fn redraw(previous: &Scene, current: &Scene) -> Option<Patch> {
    if previous.width != current.width
        || previous.height != current.height
        || previous.size != current.size
    {
        return None;
    }
    let scale = current.width as f32 / current.size.w;
    let (Layers::Parsed(old), Layers::Parsed(new)) = (&previous.layers, &current.layers) else {
        return None;
    };
    let h = current.height as usize;
    let prefix = old
        .iter()
        .zip(new)
        .take_while(|(a, b)| Arc::ptr_eq(a, b) || same(a, b))
        .count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| Arc::ptr_eq(a, b) || same(a, b))
        .count();
    let mut start = h;
    let mut end = 0;
    for n in old[prefix..old.len() - suffix]
        .iter()
        .chain(&new[prefix..new.len() - suffix])
    {
        let ink = rows(n, scale, h);
        start = start.min(ink.start);
        end = end.max(ink.end);
    }
    draw_rows(
        current,
        start..end,
        new.iter().enumerate().map(|(i, n)| (i, n.as_ref())),
    )
}

fn draw_rows<'a>(
    current: &Scene,
    Band { start, end }: Band,
    nodes: impl IntoIterator<Item = (usize, &'a usvg::Node)>,
) -> Option<Patch> {
    let scale = current.width as f32 / current.size.w;
    let h = current.height as usize;
    if end <= start {
        return Some((Vec::new(), 0..0));
    }
    if (end - start) * 4 >= h * 3 {
        return None;
    }
    // Preserve the original coordinate origin and all overlapping ink. Rows
    // below these layers cannot contribute to this update.
    let mut canvas_end = end;
    let mut layers = Vec::new();
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    // Render every overlapping layer in its original order and pixel grid.
    // Only the changed rows will be copied to the frame. render_node offsets
    // by the layer origin, so compensate and check for rounding differences.
    for (i, n) in nodes {
        // Typst starts a page with a white rectangle. White over our opaque
        // white background is a no-op even along antialiased edges.
        if i == 0
            && let usvg::Node::Path(p) = n
            && p.stroke().is_none()
            && matches!(p.fill().map(|f|f.paint()), Some(usvg::Paint::Color(c)) if *c==usvg::Color::white())
        {
            continue;
        }
        let ink = rows(n, scale, h);
        if ink.end <= start || ink.start >= end {
            continue;
        }
        let b = n.abs_layer_bounding_box()?;
        let placement = transform.pre_translate(b.x(), b.y());
        if placement.pre_translate(-b.x(), -b.y()) != transform {
            return None;
        }
        if canvas_end < h {
            canvas_end = canvas_end.max(ink.end).max(canvas_rows(n, scale, h));
        }
        layers.push((n, placement));
    }
    let mut pixels = tiny_skia::Pixmap::new(current.width, canvas_end as u32)?;
    let stride = current.width as usize * 4;
    let changed = start * stride..end * stride;
    pixels.data_mut()[changed.clone()].fill(255);
    for (node, placement) in layers {
        resvg::render_node(node, placement, &mut pixels.as_mut())?;
    }
    let mut bgra = pixels.take();
    for rgba in bgra[changed].chunks_exact_mut(4) {
        rgba.swap(0, 2);
    }
    Some((bgra, start..end))
}

pub struct Bitmap {
    dark: bool,
    pub scene: Option<Box<Scene>>,
    pub reused: bool,
    pub patched: bool,
    pub size: PageSize,
    pub width: u32,
    pub height: u32,
    bgra: Vec<u8>,
    changed: std::ops::Range<usize>,
}
// GPUI uploads a RenderImage the first time it is painted. Keep the same
// image for every unchanged strip. Cut only across white gutters so that
// device-pixel rounding cannot cut through a line of type or an illustration.
#[derive(Clone)]
pub struct Strip<T> {
    pub rows: std::ops::Range<usize>,
    pub image: T,
}

// Use the strips already uploaded for this page. Ignore a uniform patch,
// including margins on tinted paper. No PDF export or GPU readback.
pub fn ink_at<'a, T: 'a>(
    strips: &'a [Strip<T>],
    width: usize,
    size: PageSize,
    x: f32,
    y: f32,
    bytes: impl Fn(&'a T) -> Option<&'a [u8]>,
) -> bool {
    let Some(height) = strips.last().map(|s| s.rows.end) else {
        return false;
    };
    if width == 0 || height == 0 || !(0.0..size.w).contains(&x) || !(0.0..size.h).contains(&y) {
        return false;
    }
    let scale = width as f32 / size.w;
    let (x, y) = ((x * scale) as usize, (y * height as f32 / size.h) as usize);
    let r = (3.5 * scale).ceil().clamp(2., 20.) as usize;
    let mut sample = None;
    for strip in strips {
        let start = strip.rows.start.max(y.saturating_sub(r));
        let end = strip.rows.end.min(y + r + 1);
        if end <= start {
            continue;
        }
        let Some(buf) = bytes(&strip.image) else {
            continue;
        };
        for row in start..end {
            let base = (row - strip.rows.start) * width;
            let Some(pixels) =
                buf.get((base + x.saturating_sub(r)) * 4..(base + (x + r + 1).min(width)) * 4)
            else {
                continue;
            };
            for pixel in pixels.chunks_exact(4) {
                let bg = sample.get_or_insert([pixel[0], pixel[1], pixel[2]]);
                if (0..3).any(|i| pixel[i].abs_diff(bg[i]) > 8) {
                    return true;
                }
            }
        }
    }
    false
}
impl Bitmap {
    pub fn darken(&mut self, images: &[[f32; 4]]) {
        if self.dark {
            return;
        }
        let stride = self.width as usize * 4;
        let data = &mut self.bgra[self.changed.start * stride..self.changed.end * stride];
        darken(data, self.width, self.size, images);
        self.dark = true;
    }
    pub fn pixels(self) -> Vec<u8> {
        self.bgra
    }

    pub fn strips<T: Clone>(
        &mut self,
        old: &[Strip<T>],
        bytes: impl Fn(&T) -> Option<&[u8]>,
        mut make: impl FnMut(u32, u32, Vec<u8>) -> Result<T>,
    ) -> Result<Vec<Strip<T>>> {
        let stride = self.width as usize * 4;
        let h = self.height as usize;
        let changed = self.changed.clone();
        let blank = |pixels: &[u8]| {
            if self.dark {
                dark_paper(pixels)
            } else {
                white(pixels)
            }
        };
        if self.reused && changed.is_empty() && !old.is_empty() {
            return Ok(old.to_vec());
        }
        let mut cuts = Vec::new();
        if self.reused {
            let mut next = 0;
            let mut redivide = false;
            for strip in old {
                let r = &strip.rows;
                ensure!(
                    r.start == next && r.start < r.end && r.end <= h,
                    "Stale preview strips"
                );
                if r.end < h {
                    let gutter =
                        r.end.saturating_sub(2).max(changed.start)..(r.end + 2).min(changed.end);
                    if !gutter.is_empty()
                        && !blank(&self.bgra[gutter.start * stride..gutter.end * stride])
                    {
                        redivide = true;
                    }
                }
                next = r.end;
            }
            ensure!(next == h, "Missing preview strip");
            if !redivide {
                // Copy unchanged rows directly into their final strip. Leave the
                // short render buffer alone, even for a one-strip page.
                let mut result = old.to_vec();
                for (strip_index, strip) in result.iter_mut().enumerate() {
                    let r = &strip.rows;
                    let start = r.start.max(changed.start);
                    let end = r.end.min(changed.end);
                    if start >= end {
                        continue;
                    }
                    let prior = bytes(&strip.image).context("Missing page pixels")?;
                    ensure!(prior.len() == r.len() * stride, "Wrong preview resolution");
                    let patch = &self.bgra[start * stride..end * stride];
                    let offset = (start - r.start) * stride;
                    let tail = offset + patch.len();
                    if &prior[offset..tail] == patch {
                        continue;
                    }
                    let mut data = Vec::with_capacity(prior.len());
                    data.extend_from_slice(&prior[..offset]);
                    data.extend_from_slice(patch);
                    data.extend_from_slice(&prior[tail..]);
                    // Repeated edits tend to stay on one line. Split that strip
                    // once on known white gutters, avoiding extra images for
                    // other pages and a full-strip upload on every keystroke.
                    if self.scene.as_ref().is_some_and(|s| s.provisional)
                        && old.len() + 2 <= h / 96 + 4
                        && r.len() >= 128
                        && start == changed.start
                        && end == changed.end
                        && changed.len() <= 64
                    {
                        let safe = |y: usize| blank(&data[(y - 2) * stride..(y + 2) * stride]);
                        let len = r.len();
                        let top = (32..(start - r.start).saturating_sub(5))
                            .rev()
                            .find(|&y| y % 4 == 0 && safe(y))
                            .unwrap_or(0);
                        let bottom = ((end - r.start + 6).max(top + 32)..=len - 32)
                            .find(|&y| y % 4 == 0 && safe(y))
                            .unwrap_or(len);
                        if (bottom - top) * 4 <= len * 3 {
                            let mut parts = Vec::with_capacity(3);
                            for band in [0..top, top..bottom, bottom..len] {
                                if !band.is_empty() {
                                    parts.push(Strip {
                                        rows: r.start + band.start..r.start + band.end,
                                        image: make(
                                            self.width,
                                            band.len() as u32,
                                            data[band.start * stride..band.end * stride].to_vec(),
                                        )?,
                                    });
                                }
                            }
                            result.splice(strip_index..=strip_index, parts);
                            return Ok(result);
                        }
                    }
                    strip.image = make(self.width, r.len() as u32, data)?;
                }
                return Ok(result);
            }

            // Ink now crosses a cut. Recover the rest of the page before
            // finding new safe gutters.
            self.bgra.resize(h * stride, 0);
            for strip in old {
                let r = &strip.rows;
                let prior = bytes(&strip.image).context("Missing page pixels")?;
                ensure!(prior.len() == r.len() * stride, "Wrong preview resolution");
                let dest = &mut self.bgra[r.start * stride..r.end * stride];
                let start = changed.start.clamp(r.start, r.end) - r.start;
                let end = changed.end.clamp(r.start, r.end) - r.start;
                dest[..start * stride].copy_from_slice(&prior[..start * stride]);
                dest[end * stride..].copy_from_slice(&prior[end * stride..]);
            }
        }

        if self.scene.is_some() {
            // Keep the normal strip height when the next gap is close. For
            // tall figures, look above the figure before scanning past it.
            let gutter = |y: usize| blank(&self.bgra[(y - 2) * stride..(y + 2) * stride]);
            let mut top = 0;
            while top + 192 + 96 < h {
                let target = top + 192;
                let nearby = (target + 36).min(h - 96);
                let Some(end) = (target..nearby)
                    .step_by(4)
                    .chain((top + 96..=target - 4).rev().step_by(4))
                    .chain((nearby..h - 96).step_by(4))
                    .find(|&y| gutter(y))
                else {
                    break;
                };
                cuts.push(end);
                top = end;
            }
        }
        cuts.push(h);
        let mut top = 0;
        let mut result = Vec::with_capacity(cuts.len());
        for end in cuts {
            let rows = top..end;
            let buf = if top == 0 && end == h {
                std::mem::take(&mut self.bgra)
            } else {
                self.bgra[top * stride..end * stride].to_vec()
            };
            let image = make(self.width, rows.len() as u32, buf)?;
            result.push(Strip { rows, image });
            top = end;
        }
        Ok(result)
    }
}

fn white(bytes: &[u8]) -> bool {
    bytes.chunks_exact(16).all(|block| block == [255; 16])
        && bytes.chunks_exact(16).remainder().iter().all(|b| *b == 255)
}

const DARK_PAPER: [u8; 16] = 0xff111111_ff111111_ff111111_ff111111u128.to_le_bytes();

fn dark_paper(bytes: &[u8]) -> bool {
    let (blocks, tail) = bytes.as_chunks::<16>();
    tail == &DARK_PAPER[..tail.len()] && blocks.iter().all(|b| *b == DARK_PAPER)
}

// Tinymist's invert(0.933333) hue-rotate(180deg), on opaque BGRA before
// upload. Unchanged rows are already in the target palette.
fn dark_pixels<const RGBA: bool>(bytes: &mut [u8]) {
    let (blocks, tail) = bytes.as_chunks_mut::<16>();
    for block in blocks {
        if *block == [255; 16] {
            *block = DARK_PAPER;
        } else {
            dark_ink::<RGBA>(block);
        }
    }
    dark_ink::<RGBA>(tail);
}

#[inline]
fn dark_ink<const RGBA: bool>(bytes: &mut [u8]) {
    for p in bytes.chunks_exact_mut(4) {
        let (b, g, r) = if RGBA {
            (p[2], p[1], p[0])
        } else {
            (p[0], p[1], p[2])
        };
        if b == g && g == r {
            let shade = 238 - (b as u16 * 13 / 15) as u8;
            p.copy_from_slice(&[shade, shade, shade, 255]);
        } else {
            let twice_y = (54 * r as i32 + 183 * g as i32 + 19 * b as i32 + 64) >> 7;
            let channel = |c: u8| (238 + (c as i32 - twice_y) * 13 / 15).clamp(0, 255) as u8;
            p.copy_from_slice(&[channel(b), channel(g), channel(r), 255]);
        }
    }
}

pub fn darken(bytes: &mut [u8], width: u32, size: PageSize, images: &[[f32; 4]]) {
    darken_at(bytes, width, size, images, 0)
}

pub fn darken_at(
    bytes: &mut [u8],
    width: u32,
    size: PageSize,
    images: &[[f32; 4]],
    top_row: usize,
) {
    if images.is_empty() {
        return dark_pixels::<false>(bytes);
    }
    // Embedded images require a full render. Protect their rectangles
    // without allocating a second page or a per-pixel mask.
    let scale = width as f32 / size.w;
    let stride = width as usize * 4;
    let mut spans = images
        .iter()
        .map(|&[l, t, r, b]| {
            (
                ((l * scale).floor() as usize).min(width as usize) * 4,
                ((r * scale).ceil() as usize).min(width as usize) * 4,
                (t * scale).floor() as usize,
                (b * scale).ceil() as usize,
            )
        })
        .collect::<Vec<_>>();
    spans.sort_unstable();
    for (y, row) in bytes.chunks_exact_mut(stride).enumerate() {
        let y = y + top_row;
        let mut start = 0;
        for &(left, right, top, bottom) in &spans {
            if y < top || y >= bottom || left >= right {
                continue;
            }
            if left > start {
                dark_pixels::<false>(&mut row[start..left]);
            }
            start = start.max(right);
        }
        dark_pixels::<false>(&mut row[start..]);
    }
}

fn image_bounds(nodes: &[usvg::Node], out: &mut Vec<[f32; 4]>, depth: usize) {
    if depth > 64 {
        return;
    }
    for node in nodes {
        if out.len() == 512 {
            break;
        }
        match node {
            usvg::Node::Group(g) => image_bounds(g.children(), out, depth + 1),
            usvg::Node::Image(_) => {
                let b = node.abs_stroke_bounding_box();
                out.push([b.left(), b.top(), b.right(), b.bottom()]);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
pub fn rasterize(encoded: &str, width: u32, previous: Option<&Scene>) -> Result<Bitmap> {
    render_page(encoded, width, previous, false)
}

pub fn render_page(
    encoded: &str,
    width: u32,
    previous: Option<&Scene>,
    dark: bool,
) -> Result<Bitmap> {
    ensure!(
        encoded.len() <= 48 * 1024 * 1024,
        "SVG exceeds preview limit"
    );
    let svg = STANDARD.decode(encoded)?;
    let opt = render_options();
    let mut bitmap = rasterize_svg(&svg, width, previous, &opt, dark)?;
    if dark && bitmap.reused {
        bitmap.darken(&[]);
    }
    Ok(bitmap)
}

fn render_options() -> usvg::Options<'static> {
    // Typst uses 72 points per inch for page coordinates on the socket.
    let mut opt = usvg::Options {
        dpi: 72.,
        ..Default::default()
    };
    // Only embedded image data is allowed. Never resolve a path in a document.
    opt.image_href_resolver.resolve_string = Box::new(|_, _| None);
    opt
}

fn rasterize_svg(
    svg: &[u8],
    width: u32,
    previous: Option<&Scene>,
    opt: &usvg::Options<'_>,
    dark: bool,
) -> Result<Bitmap> {
    // A normal edit needs only a structural XML pass and a small SVG made
    // from the changed groups. Keep the full renderer as the reference for
    // anything we cannot prove independent, including missing glyphs.
    let xml = if svg.len() <= MAX_SVG {
        std::str::from_utf8(svg).ok().and_then(|s| {
            usvg::roxmltree::Document::parse_with_options(
                s,
                usvg::roxmltree::ParsingOptions {
                    nodes_limit: 8192,
                    ..Default::default()
                },
            )
            .ok()
        })
    } else {
        None
    };
    let mut source = xml.as_ref().and_then(PageSource::read);
    if let (Some(doc), Some(index), Some(prev)) = (&xml, &source, previous)
        && width == prev.width
        && let Some((mut current, (bgra, changed))) = index.update(Some(doc), prev, opt)
    {
        current.source = source.take();
        return Ok(Bitmap {
            dark: false,
            size: current.size,
            width,
            height: current.height,
            scene: Some(Box::new(current)),
            reused: true,
            changed,
            patched: true,
            bgra,
        });
    }
    let tree = if let Some(doc) = xml.as_ref() {
        usvg::Tree::from_xmltree(doc, opt)?
    } else {
        usvg::Tree::from_data(svg, opt)?
    };
    let size = PageSize {
        w: tree.size().width(),
        h: tree.size().height(),
    };
    let ratio = size.h / size.w;
    ensure!(
        (0.01..=100.).contains(&ratio),
        "Unsupported page proportions"
    );
    let w = width.clamp(1, 3072) as f32;
    let w = w
        .min(6144. / ratio)
        .min((5_000_000. / ratio).sqrt())
        .floor()
        .max(1.) as u32;
    let h = (w as f32 * ratio).ceil() as u32;
    let nodes = tree.root().children();
    // The larger cap limits the inspection of transient paths only. A dense
    // page retains the bounded XML index and one pair of row numbers per group.
    let source = source.filter(|x| x.parts.len() == nodes.len());
    let mut budget = SCENE_BUDGET * 6;
    let scene = if svg.len() <= MAX_SVG && reusable(nodes, &mut budget, 0) {
        let layers = if SCENE_BUDGET * 6 - budget <= SCENE_BUDGET {
            Some(Layers::Parsed(
                nodes.iter().cloned().map(Arc::new).collect(),
            ))
        } else {
            source.as_ref().map(|_| {
                Layers::Indexed(
                    nodes
                        .iter()
                        .map(|n| rows(n, w as f32 / size.w, h as usize))
                        .collect(),
                )
            })
        };
        layers.map(|layers| {
            Box::new(Scene {
                sheet: None,
                provisional: false,
                outlines: Default::default(),
                source,
                layers,
                size,
                width: w,
                height: h,
            })
        })
    } else {
        None
    };
    if let (Some(current), Some(prev)) = (&scene, previous)
        && let Some((bgra, changed)) = redraw(prev, current)
    {
        return Ok(Bitmap {
            dark: false,
            scene,
            reused: true,
            changed,
            patched: false,
            size,
            width: w,
            height: h,
            bgra,
        });
    }
    let mut images = Vec::new();
    if dark && scene.is_none() {
        image_bounds(nodes, &mut images, 0);
    }
    let mut pixels = tiny_skia::Pixmap::new(w, h).context("Invalid preview dimensions")?;
    pixels.data_mut().fill(255);
    let scale = w as f32 / size.w;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    let mut bgra = pixels.take();
    if dark && images.is_empty() {
        // Fold RGBA → BGRA into the palette conversion on text pages.
        dark_pixels::<true>(&mut bgra);
    } else {
        for rgba in bgra.chunks_exact_mut(4) {
            rgba.swap(0, 2);
        }
        if dark {
            darken(&mut bgra, w, size, &images);
        }
    }
    Ok(Bitmap {
        dark,
        scene,
        reused: false,
        changed: 0..h as usize,
        patched: false,
        size,
        width: w,
        height: h,
        bgra,
    })
}

#[cfg(test)]
#[path = "live_pages_tests.rs"]
mod tests;
