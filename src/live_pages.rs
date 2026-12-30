// SPDX-License-Identifier: GPL-3.0-or-later
//! Page numbers are zero-based here and one-based on the preview socket.
use anyhow::{Context as _, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use resvg::{tiny_skia, usvg};
use std::collections::BTreeMap;
use std::sync::Arc;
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageSize {
    pub w: f32,
    pub h: f32,
}
impl Default for PageSize {
    fn default() -> Self {
        Self {
            w: 595.28,
            h: 841.89,
        }
    }
}
#[derive(Debug, Clone, Copy)]
pub struct SlotRect {
    pub index: usize,
    pub top: f32,
    pub height: f32,
}

/// A single-page hint may postpone validation, never skip it. Do not defer
/// pages already stale at the beginning of a typing burst.
#[derive(Clone, Copy)]
pub struct PageBatch {
    primary: usize,
    base: u64,
    since: Instant,
}
impl PageBatch {
    pub fn start(previous: Option<Self>, primary: usize, base: u64, now: Instant) -> Self {
        previous.filter(|b| b.primary == primary).unwrap_or(Self {
            primary,
            base,
            since: now,
        })
    }
    pub fn waits(&self, index: usize, revision: u64) -> bool {
        index != self.primary && revision >= self.base
    }
    pub fn delay(&self, now: Instant) -> Duration {
        Duration::from_millis(600)
            .saturating_sub(now.saturating_duration_since(self.since))
            .min(Duration::from_millis(175))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bookmark {
    pub index: usize,
    ratio: f32,
    horizontal: f32,
    pub zoom: f32,
}

impl Bookmark {
    pub fn encode(self) -> (usize, f32, f32, f32) {
        (self.index, self.ratio, self.horizontal, self.zoom)
    }
    pub fn decode((index, ratio, horizontal, zoom): (usize, f32, f32, f32)) -> Option<Self> {
        (index < MAX_PAGES
            && (-32.0..=1.).contains(&ratio)
            && (0.0..=1.).contains(&horizontal)
            && (0.25..=5.).contains(&zoom))
        .then_some(Self {
            index,
            ratio,
            horizontal,
            zoom,
        })
    }
}

// Store explicit jumps only. Scrolling and every keystroke in Follow mode
// should not fill the back stack.
#[derive(Default)]
pub struct History {
    back: Vec<Bookmark>,
    forward: Vec<Bookmark>,
}
impl History {
    pub fn available(&self) -> (bool, bool) {
        (!self.back.is_empty(), !self.forward.is_empty())
    }
    pub fn record(&mut self, pos: Bookmark) {
        if self.back.last() != Some(&pos) {
            if self.back.len() == 64 {
                self.back.remove(0);
            }
            self.back.push(pos);
        }
        self.forward.clear();
    }
    pub fn step(&mut self, forward: bool, here: Bookmark) -> Option<Bookmark> {
        let (from, to) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        let pos = from.pop()?;
        to.push(here);
        Some(pos)
    }
}

#[derive(Default)]
pub struct Layout {
    pub total: usize,
    sizes: BTreeMap<usize, PageSize>,
    // Cumulative height deltas only for pages with a non-default size.
    // A uniform document needs no per-page index, even while scrolling.
    offsets: Vec<(usize, f64)>,
    pub width: f32,
    pub height: f32,
    pub zoom: f32,
    pub x: f32,
    pub y: f32,
}

impl Layout {
    pub fn current(&self) -> usize {
        self.visible()
            .max_by(|a, b| {
                let area = |r: &SlotRect| (r.top + r.height).min(self.height) - r.top.max(0.);
                area(a)
                    .total_cmp(&area(b))
                    .then_with(|| b.index.cmp(&a.index))
            })
            .map_or(0, |p| p.index)
    }
    pub fn single_page(&self) -> u32 {
        self.current() as u32 + 1
    }
    pub fn fit_zoom(&self, index: usize) -> f32 {
        let size = self.size(index);
        ((self.height - 2. * GAP).max(1.) * size.w / (self.width - 2. * GAP).max(32.) / size.h)
            .clamp(0.25, 1.)
    }
    pub fn bookmark(&self) -> Bookmark {
        let first = self.visible().next();
        Bookmark {
            index: first.map_or(0, |r| r.index),
            ratio: first.map_or(0., |r| -r.top / r.height),
            horizontal: self.x / self.width().max(1.),
            zoom: self.zoom,
        }
    }
    pub fn restore(&mut self, pos: Bookmark) {
        let page = pos.index.min(self.total.saturating_sub(1));
        self.y = self.top(page) + pos.ratio * self.height_for(self.size(page));
        self.x = pos.horizontal * self.width();
        self.clamp();
    }
    pub fn new() -> Self {
        Self {
            zoom: 1.,
            total: 1,
            ..Default::default()
        }
    }
    pub fn width(&self) -> f32 {
        (self.width - 2. * GAP).max(32.) * self.zoom
    }
    pub fn left(&self) -> f32 {
        ((self.width - self.width()) / 2.).max(GAP) - self.x
    }
    fn default_size(&self) -> PageSize {
        self.sizes.get(&0).copied().unwrap_or_default()
    }
    pub fn size(&self, i: usize) -> PageSize {
        self.sizes
            .get(&i)
            .copied()
            .unwrap_or_else(|| self.default_size())
    }
    fn height_for(&self, s: PageSize) -> f32 {
        (self.width() * s.h / s.w).max(1.)
    }
    fn reindex(&mut self, from: usize) {
        let first = from.max(1);
        self.offsets
            .truncate(self.offsets.partition_point(|(n, _)| *n < first));
        let mut delta = self.offsets.last().map_or(0., |v| v.1);
        let normal = self.height_for(self.default_size()) as f64;
        for (&i, &size) in self.sizes.range(first..) {
            delta += self.height_for(size) as f64 - normal;
            self.offsets.push((i, delta));
        }
    }
    pub fn set_count(&mut self, n: usize) {
        if n < self.total {
            self.sizes.split_off(&n);
            self.offsets
                .truncate(self.offsets.partition_point(|(i, _)| *i < n));
        }
        self.total = n;
    }
    pub fn set_size(&mut self, index: usize, size: PageSize) {
        let old = self.sizes.get(&index).copied();
        if old == Some(size) {
            return;
        }
        if index != 0 && size == self.default_size() {
            if old.is_none() {
                return;
            }
            self.sizes.remove(&index);
        } else {
            self.sizes.insert(index, size);
        }
        self.reindex(index);
    }
    pub fn top(&self, index: usize) -> f32 {
        let h = self.height_for(self.default_size());
        let k = self.offsets.partition_point(|(i, _)| *i < index);
        let delta = if k == 0 { 0. } else { self.offsets[k - 1].1 };
        (GAP as f64 + (h + GAP) as f64 * index as f64 + delta) as f32
    }
    pub fn thumb(&self) -> (f32, f32) {
        let h = self.height.max(0.);
        let max = self.max_y();
        if max <= 0. || h <= 22. {
            return (0., h);
        }
        let length = (h * h / (h + max)).max(22.).min(h);
        ((h - length) * (self.y / max).clamp(0., 1.), length)
    }

    // Match Zed ScrollbarLayout::compute_click_offset. Track clicks
    // center the thumb. Drags preserve the original grab point.
    pub fn scroll_to_pointer(&mut self, pointer: f32, grab: Option<f32>) {
        let (_, length) = self.thumb();
        let travel = self.height - length;
        if travel > 0. && pointer.is_finite() {
            let offset = grab.unwrap_or(length * 0.5);
            let fraction = ((pointer - offset) / travel).clamp(0., 1.);
            self.y = self.max_y() * fraction;
        }
    }

    pub fn max_y(&self) -> f32 {
        (self.top(self.total) - self.height).max(0.)
    }
    pub fn clamp(&mut self) {
        self.x = self
            .x
            .clamp(0., (self.width() + 2. * GAP - self.width).max(0.));
        self.y = self.y.clamp(0., self.max_y());
    }
    pub fn neighbor(&self, forward: bool, width: u32, retained: usize) -> Option<usize> {
        let index = if forward {
            self.visible().last()?.index + 1
        } else {
            self.visible().next()?.index.checked_sub(1)?
        };
        if index >= self.total {
            return None;
        }
        let cost = self.page_cost(index, width)?;
        (retained.saturating_add(cost) <= MAX_CACHE).then_some(index)
    }
    fn page_cost(&self, index: usize, width: u32) -> Option<usize> {
        let s = self.size(index);
        let height = (width as f32 * s.h / s.w).ceil() as usize;
        let cost = height.checked_mul(width as usize * 4)?;
        (cost <= 8 * 1024 * 1024).then_some(cost)
    }
    // For two uncached pages on screen, overlap the requests only if both
    // images fit. A scroll into one page must not fetch another hidden page.
    pub fn visible_pair(&self, first: usize, width: u32, retained: usize) -> Option<usize> {
        let (start, end) = self.visible_span()?;
        if start.index == end || !(start.index..=end).contains(&first) {
            return None;
        }
        let second = start.index + usize::from(first == start.index);
        let total = retained
            .checked_add(self.page_cost(first, width)?)?
            .checked_add(self.page_cost(second, width)?)?;
        (total <= MAX_CACHE).then_some(second)
    }
    // A jump can precede the diagnostic for an invalid edit. Keep a
    // bounded fallback until a page in the new viewport actually exists.
    pub fn cache_span<T>(&self, pages: &BTreeMap<usize, T>) -> (usize, usize) {
        let (first, end) = self
            .visible_span()
            .map_or((0, 0), |(r, end)| (r.index, end));
        if pages.is_empty() || pages.range(first..=end).next().is_some() {
            return (first, end);
        }
        let near = pages
            .keys()
            .copied()
            .min_by_key(|i| i.abs_diff(first))
            .unwrap_or(first);
        (near, near)
    }

    // While compilation is blocked allow scrolling and zooming within
    // contiguous cached pages. Never scroll onto a white placeholder.
    pub fn clamp_cached<T>(&mut self, pages: &BTreeMap<usize, T>) {
        let current = self.current();
        let Some(i) = pages.keys().copied().min_by_key(|i| i.abs_diff(current)) else {
            return;
        };
        let (mut first, mut end) = (i, i);
        while first > 0 && pages.contains_key(&(first - 1)) {
            first -= 1;
        }
        while pages.contains_key(&(end + 1)) {
            end += 1;
        }
        let lo = self.top(first) - GAP;
        let hi = self.top(end + 1) - self.height;
        self.y = self.y.clamp(lo.min(hi), lo.max(hi));
        self.clamp();
    }

    // Positive page heights and gaps make the visible indices contiguous.
    pub fn visible_span(&self) -> Option<(SlotRect, usize)> {
        let mut slots = self.visible();
        let first = slots.next()?;
        Some((first, slots.last().unwrap_or(first).index))
    }
    pub fn visible(&self) -> impl Iterator<Item = SlotRect> + '_ {
        let mut low = 0;
        let mut high = self.total;
        if self.offsets.is_empty() {
            low = (((self.y - GAP) / (self.height_for(self.default_size()) + GAP)).floor()
                as usize)
                .min(high);
            high = low;
        }
        while low < high {
            let mid = (low + high) / 2;
            if self.top(mid + 1) <= self.y {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        let mut top = self.top(low) - self.y;
        (low..self.total)
            .map_while(move |index| {
                if top >= self.height {
                    return None;
                }
                let height = self.height_for(self.size(index));
                let rect = SlotRect { index, top, height };
                top += height + GAP;
                Some(rect)
            })
            .filter(|rect| rect.top + rect.height > 0.)
            .take(24)
    }
    // Preserve the point under the pointer on zoom, including documents with
    // mixed page sizes. The origin is relative to the preview canvas.
    pub fn resize_viewport(&mut self, width: f32, height: f32) {
        if width <= 0. || height <= 0. {
            return;
        }
        self.resize_around(
            width,
            height,
            self.zoom,
            (self.width * 0.5, self.height * 0.5),
            (width * 0.5, height * 0.5),
        );
    }
    pub fn resize(&mut self, w: f32, h: f32, zoom: f32, anchor: (f32, f32)) {
        self.resize_around(w, h, zoom, anchor, anchor);
    }
    fn resize_around(&mut self, w: f32, h: f32, zoom: f32, anchor: (f32, f32), to: (f32, f32)) {
        let (ax, ay) = anchor;
        let x = (ax - self.left()) / self.width();
        let row = self
            .visible()
            .take_while(|p| p.top <= ay)
            .last()
            .or_else(|| self.visible().next());
        let first = self.width <= 0.;
        self.width = w;
        self.height = h;
        self.zoom = zoom.clamp(0.25, 5.);
        if !self.offsets.is_empty() {
            self.reindex(1);
        }
        if !first {
            self.x = 0.;
            self.x = self.left() + x * self.width() - to.0;
            if let Some(p) = row {
                // The gutter between sheets is fixed in screen pixels.
                let ratio = ((ay - p.top) / p.height).clamp(0., 1.);
                let gap = ay - p.top - ratio * p.height;
                self.y =
                    self.top(p.index) + ratio * self.height_for(self.size(p.index)) + gap - to.1;
            }
        }
        self.clamp();
    }
    // Retain the same document point as dimensions become known out of order.
    pub fn update_size(&mut self, index: usize, size: PageSize) {
        if self.size(index) == size {
            self.set_size(index, size);
            return;
        }
        let middle = self.height * 0.5;
        let row = self
            .visible()
            .find(|p| p.top + p.height >= middle)
            .or_else(|| self.visible().last());
        self.set_size(index, size);
        if let Some(row) = row {
            let ratio = ((middle - row.top) / row.height).clamp(0., 1.);
            self.y = self.top(row.index) - row.top
                + ratio * (self.height_for(self.size(row.index)) - row.height);
            self.clamp();
        }
    }
    pub fn cursor_on(
        &self,
        page: usize,
        position: Option<(usize, f32, f32)>,
    ) -> Option<(f32, f32)> {
        let (index, x, y) = position?;
        let size = self.size(page);
        if page != index
            || page >= self.total
            || !(0.0..=size.w).contains(&x)
            || !(0.0..=size.h).contains(&y)
        {
            return None;
        }
        let scale = self.width() / size.w;
        Some((x * scale, y * scale))
    }
    pub fn jump(&mut self, index: usize, x: f32, y: f32) {
        self.reveal_at(index, x, y, false);
    }
    pub fn reveal_at(&mut self, index: usize, x: f32, y: f32, center: bool) {
        let s = self.size(index);
        let scale = self.width() / s.w;
        let target = self.top(index) + y * scale;
        if center {
            self.y = target - self.height * 0.5;
        } else if target < self.y + 12. || target > self.y + self.height - 20. {
            self.y = target - self.height * 0.35;
        }
        let pos = self.left() + x * scale;
        if pos < 0. || pos > self.width {
            self.x += pos - self.width * 0.5;
        }
        self.clamp()
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<(usize, f32, f32)> {
        let col = x - self.left();
        if !(0.0..self.width()).contains(&col) {
            return None;
        }
        let p = self
            .visible()
            .find(|p| y >= p.top && y < p.top + p.height)?;
        let scale = self.size(p.index).w / self.width();
        Some((p.index, col * scale, (y - p.top) * scale))
    }
}

// Measure the gesture in logical screen pixels, independently of paper zoom.
pub fn is_click(dragged: &mut bool, delta: (f32, f32), scale: f32) -> bool {
    *dragged |= (delta.0.abs() + delta.1.abs()) * scale >= 2.;
    !*dragged
}

// panelScrollTo uses Typst's line_column_to_byte, unlike UTF-16 LSP ranges.
pub fn preview_column<'a>(chunks: impl Iterator<Item = &'a str>) -> u32 {
    chunks.map(|s| s.chars().count() as u32).sum()
}

// Tinymist may return several placements of the same source span.
pub fn parse_jump(data: &[u8], current: usize) -> Option<(usize, f32, f32)> {
    let text = std::str::from_utf8(data.strip_prefix(b"jump,")?).ok()?;
    let mut best = None;
    let mut distance = usize::MAX;
    for target in text.split(',').filter_map(|candidate| {
        let mut parts = candidate.split_ascii_whitespace();
        let page = parts.next()?.parse::<usize>().ok()?.checked_sub(1)?;
        let x = parts.next()?.parse::<f32>().ok()?;
        let y = parts.next()?.parse::<f32>().ok()?;
        (parts.next().is_none()
            && page < MAX_PAGES
            && x.is_finite()
            && y.is_finite()
            && x >= 0.
            && y >= 0.)
            .then_some((page, x, y))
    }) {
        let d = target.0.abs_diff(current);
        if d < distance {
            distance = d;
            best = Some(target);
        } else if d == distance && best != Some(target) {
            best = None;
        }
    }
    best
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CursorSync {
    Follow,
    Click,
    Reveal,
    DoubleClick,
}

impl CursorSync {
    pub fn auto_center(self, always: bool) -> bool {
        always || self == Self::DoubleClick
    }

    pub fn allowed(self, following: bool, click_only: bool) -> bool {
        matches!(self, Self::Reveal | Self::DoubleClick)
            || (following && (self == Self::Click || !click_only))
    }

    // Each mouse selection gets a fresh ID, even at the same offset. Drags
    // keep it. A click inside selected text may have no separate End event.
    pub fn selection<T: Eq>(
        active: &mut Option<(usize, T)>,
        key: (usize, T),
        local_pending: bool,
    ) -> Option<Self> {
        let sync = match active.as_ref() {
            Some(previous) if *previous == key => None,
            Some((id, _)) if *id == key.0 => Some(Self::Follow),
            _ if local_pending => Some(Self::Click),
            _ => Some(Self::Follow),
        };
        *active = local_pending.then_some(key);
        sync
    }
}

type DocumentPoint = (usize, f32, f32);
pub const RING_RGB: u32 = 0x66bab7;
pub const RING_BORDER: f32 = 2.;
const LIFETIME: Duration = Duration::from_millis(400);

#[derive(Default)]
pub struct CursorMarker {
    pub position: Option<DocumentPoint>,
    last_move: Option<Instant>,
    rings: Vec<(Instant, DocumentPoint)>,
}

impl CursorMarker {
    // A new click must survive source-position deduplication, but should
    // neither erase earlier rings nor invalidate the verified glyph run.
    pub fn prepare(&mut self, sync: CursorSync) {
        if sync != CursorSync::Follow {
            self.position = None;
            self.last_move = None;
        }
    }

    pub fn show(&mut self, pos: DocumentPoint, now: Instant) -> bool {
        if self.position == Some(pos) {
            return false;
        }
        let typing = self.position.is_some_and(|p| p.0 == pos.0)
            && self
                .last_move
                .is_some_and(|t| now.duration_since(t) < Duration::from_millis(180));
        self.position = Some(pos);
        self.last_move = Some(now);
        self.rings
            .retain(|(t, _)| now.duration_since(*t) < LIFETIME);
        if typing {
            if let Some((_, last)) = self.rings.last_mut() {
                *last = pos;
            }
        } else {
            // Bound simultaneous rings even for synthetic input.
            if self.rings.len() == 32 {
                self.rings.remove(0);
            }
            self.rings.push((now, pos));
        }
        true
    }

    pub fn frames(
        &self,
        now: Instant,
        width: f32,
    ) -> impl Iterator<Item = (DocumentPoint, f32, u32)> + '_ {
        self.rings.iter().filter_map(move |&(start, pos)| {
            let (radius, alpha) = ripple(now.duration_since(start), width)?;
            Some((pos, radius, (RING_RGB << 8) | alpha))
        })
    }
}

// Tinymist's .typst-jump-ripple animates the content box to 10vw with
// a 2px border outside it. The viewport is the preview, independent of zoom.
fn ripple(elapsed: Duration, width: f32) -> Option<(f32, u32)> {
    if elapsed >= LIFETIME {
        return None;
    }
    let t = elapsed.as_secs_f32() / LIFETIME.as_secs_f32();
    Some((
        RING_BORDER + width * 0.05 * t,
        (255. * (1. - 0.99 * t)).round() as u32,
    ))
}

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
mod tests {
    use super::*;

    pub(super) fn cursor_frame(fingerprint: u8) -> Vec<u8> {
        // One page, no module changes. The last 8 bytes before the page table
        // describe the glyph cache and can vary independently of the page.
        let mut frame = b"diff-v1,".to_vec();
        frame.extend([0u8; 32]);
        frame.extend([fingerprint; 16]);
        frame.extend(595f32.to_le_bytes());
        frame.extend(842f32.to_le_bytes());
        let trailer: [i32; 33] = [
            0,
            0,
            -32,
            1,
            0,
            1,
            -24,
            0,
            -64,
            1,
            -24,
            1,
            -20,
            1,
            3,
            -116,
            0,
            5,
            -128,
            0,
            6,
            -128,
            0,
            4,
            -128,
            0,
            7,
            -60,
            0,
            i32::from_le_bytes(*b"tsvr"),
            0,
            -68,
            5,
        ];
        frame.extend(trailer.into_iter().flat_map(i32::to_le_bytes));
        frame
    }

    #[test]
    fn scrollbar_jumps_to_pointer_in_one_click_in_short_and_long_documents() {
        for total in [2, 40, 1000] {
            let mut layout = Layout::new();
            layout.width = 620.;
            layout.height = 490.;
            layout.total = total;
            for y in [318., 161., 245.] {
                layout.scroll_to_pointer(y, None);
                let (top, h) = layout.thumb();
                assert!((top + h / 2. - y).abs() < 0.001);
            }
            layout.scroll_to_pointer(490., None);
            assert_eq!(layout.y, layout.max_y());
            layout.scroll_to_pointer(0., None);
            assert_eq!(layout.y, 0.);
        }
    }
    #[test]
    fn scrollbar_grip_stays_under_pointer_and_clamps_outside_window() {
        let mut layout = Layout::new();
        layout.width = 480.;
        layout.height = 580.;
        layout.total = 100;
        layout.scroll_to_pointer(155., Some(6.));
        assert!((layout.thumb().0 - 149.).abs() < 0.001);
        layout.scroll_to_pointer(650., Some(6.));
        assert_eq!(layout.y, layout.max_y());
        layout.scroll_to_pointer(-30., Some(6.));
        assert_eq!(layout.y, 0.);
        layout.height = 20.;
        layout.scroll_to_pointer(19., None);
        assert_eq!(layout.y, 0.);
    }
    #[test]
    fn a_drag_returning_to_the_origin_is_still_a_selection() {
        let mut drag = false;
        assert!(is_click(&mut drag, (1., 0.), 1.));
        assert!(!is_click(&mut drag, (1., 0.), 2.));
        assert!(!is_click(&mut drag, (0., 0.), 2.));
        assert!(is_click(&mut false, (3., 0.), 0.5));
    }

    #[test]
    fn resizing_keeps_the_center_even_on_deep_mixed_pages() {
        let mut l = sample();
        l.y = l.top(34) + 125.;
        let center = |l: &Layout| l.hit(l.width / 2., l.height / 2.).unwrap();
        let p = center(&l);
        for (w, h) in [(870., 510.), (610., 460.), (1200., 750.)] {
            l.resize_viewport(w, h);
            l.update_size(8, PageSize { w: 400., h: w });
            let q = center(&l);
            assert_eq!(p.0, q.0);
            assert!((p.1 - q.1).abs() < 0.05 && (p.2 - q.2).abs() < 0.05);
        }
        l.resize_viewport(0., 0.);
        assert_eq!(l.width, 1200.);
    }
    #[test]
    fn zoom_keeps_mouse_location_and_does_not_scale_page_gaps() {
        let mut l = sample();
        l.y = l.top(12) - 4.;
        l.resize(l.width, l.height, 1.5, (300., 0.));
        assert!((l.top(12) - l.y - 4.).abs() < 0.01);
        let p = l.hit(240., 320.).unwrap();
        l.resize(l.width, l.height, 2., (240., 320.));
        let q = l.hit(240., 320.).unwrap();
        assert_eq!(p.0, q.0);
        assert!((p.1 - q.1).abs() < 0.01 && (p.2 - q.2).abs() < 0.01);
    }

    #[test]
    fn page_hint_follows_the_edited_page_and_resets_on_unknown_data() {
        let mut h = delta::Store::default();
        let mut frame = cursor_frame(7);
        let first = frame[40..64].to_vec();
        frame.splice(64..64, first);
        let n = frame.len();
        for (word, value) in [
            (2, -56i32),
            (3, 2),
            (8, -88),
            (15, -140),
            (18, -152),
            (21, -152),
            (24, -152),
        ] {
            let offset = n - 132 + word * 4;
            frame[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        assert!(!h.apply(&frame));
        assert_eq!(h.history.preferred(), None);
        frame[64] ^= 1;
        assert!(!h.apply(&frame));
        assert_eq!(h.history.preferred(), Some(1));
        frame[40] ^= 1;
        assert!(!h.apply(&frame));
        assert_eq!(h.history.preferred(), Some(0));
        assert!(h.history.only_one());
        frame[40] ^= 1;
        frame[64] ^= 1;
        assert!(!h.apply(&frame));
        assert!(!h.history.only_one());
        frame[56] ^= 1;
        assert!(!h.apply(&frame));
        assert!(!h.history.only_one());
        assert!(!h.apply(b"new,"));
        assert!(!h.history.only_one());
        assert_eq!(h.history.preferred(), None);
    }

    #[test]
    fn full_frames_reset_history_and_seed_the_next_comparison() {
        let mut history = delta::Store::default();
        let initial = cursor_frame(42);
        let mut reset = initial.clone();
        reset.splice(..8, b"new,".iter().copied());
        assert!(!history.apply(&reset));
        assert!(history.apply(&initial));
        assert!(!history.apply(&reset));
        assert!(!history.apply(&cursor_frame(43)));
        assert!(history.history.only_one());
    }
    #[test]
    fn garbage_collection_alone_does_not_export_pages() {
        let mut history = delta::Store::default();
        let mut frame = cursor_frame(42);
        assert!(!history.apply(&frame));
        // Tinymist retires one 16-byte vector after an edit. The page
        // table and the three other module lists are unchanged.
        frame.splice(8..8, [57; 16]);
        let n = frame.len();
        frame[n - 72..n - 68].copy_from_slice(&(-132i32).to_le_bytes());
        frame[n - 68..n - 64].copy_from_slice(&1i32.to_le_bytes());
        assert!(history.apply(&frame));
        frame[56] ^= 1;
        assert!(!history.apply(&frame));
        frame[n - 68..n - 64].copy_from_slice(&2i32.to_le_bytes());
        assert!(!history.apply(&frame));
    }

    #[test]
    fn preview_coordinates_count_non_bmp_characters_once() {
        assert_eq!(preview_column(["A😀", "星図𝑥"].into_iter()), 5);
        assert_eq!(preview_column([""].into_iter()), 0);
    }

    #[test]
    fn cursor_is_visible_without_scrolling_and_tracks_zoom() {
        let mut l = sample();
        let position = parse_jump(b"jump,1 90 120", 0).unwrap();
        l.jump(position.0, position.1, position.2);
        assert_eq!(l.y, 0.);
        assert_eq!(l.cursor_on(0, Some(position)), Some((90., 120.)));
        assert_eq!(l.cursor_on(1, Some(position)), None);
        assert_eq!(l.cursor_on(0, None), None);
        assert_eq!(l.cursor_on(0, Some((0, 900., 10.))), None);
        l.resize(620., 800., 2., (0., 0.));
        assert_eq!(l.cursor_on(0, Some(position)), Some((180., 240.)));
        assert_eq!(l.cursor_on(3, Some((3, 50., 60.))), Some((75., 90.)));
    }

    #[test]
    fn only_unchanged_cursor_frames_can_skip_export() {
        let mut history = delta::Store::default();
        let mut frame = cursor_frame(1);
        assert!(!history.apply(&frame));
        assert!(history.apply(&frame));
        frame[32] = 17;
        assert!(history.apply(&frame));
        frame[56..60].copy_from_slice(&420f32.to_le_bytes());
        assert!(!history.apply(&frame));
        assert!(!history.apply(&cursor_frame(2)));
        for end in [68, 56, 44, 32] {
            let mut changed = cursor_frame(2);
            let pos = changed.len() - end;
            changed[pos] = 1;
            assert!(!history.apply(&changed));
        }
    }

    #[test]
    fn reconnect_or_unknown_format_forces_a_new_export() {
        let mut history = delta::Store::default();
        let frame = cursor_frame(3);
        assert!(!history.apply(&frame));
        for n in 0..frame.len() {
            assert!(!history.apply(&frame[..n]));
            assert!(!history.apply(&frame));
        }
        for offset in [120, 116, 16, 12, 4] {
            let mut invalid = frame.clone();
            invalid[frame.len() - offset] = 0xff;
            assert!(!history.apply(&invalid));
            assert!(!history.apply(&frame));
        }
        assert!(!history.apply(b"new,"));
        assert!(!history.apply(&frame));
    }

    // Reassemble the same strips as GPUI for pixel-level assertions.
    fn rasterize(encoded: &str, width: u32, previous: Option<(&Scene, &[u8])>) -> Result<Bitmap> {
        let mut b = super::rasterize(encoded, width, previous.map(|p| p.0))?;
        let old: Vec<_> = previous
            .into_iter()
            .map(|(s, buf)| Strip {
                rows: 0..s.height as usize,
                image: buf.to_vec(),
            })
            .collect();
        let strips = b.strips(&old, |v| Some(v.as_slice()), |_, _, data| Ok(data))?;
        b.bgra = strips.into_iter().flat_map(|s| s.image).collect();
        Ok(b)
    }

    fn sample() -> Layout {
        let mut l = Layout::new();
        l.total = 40;
        l.resize(620., 800., 1., (0., 0.));
        l.set_size(0, PageSize { w: 600., h: 800. });
        l.set_size(3, PageSize { w: 800., h: 400. });
        l
    }

    #[test]
    fn typing_batches_only_the_known_unchanged_neighbor() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let batch = PageBatch::start(None, 1, 20, now);
        assert!(!batch.waits(1, 20));
        assert!(batch.waits(0, 20));
        assert!(!batch.waits(0, 19));
        let continued = PageBatch::start(Some(batch), 1, 21, now + Duration::from_millis(110));
        assert!(continued.waits(0, 20));
        assert!(!PageBatch::start(Some(continued), 0, 22, now).waits(1, 20));
        let last = PageBatch::start(Some(continued), 1, 25, now + Duration::from_millis(590));
        assert!(last.delay(now + Duration::from_millis(590)) <= Duration::from_millis(10));
    }

    #[test]
    fn jump_history_keeps_position_zoom_and_stays_bounded() {
        let mut l = Layout::new();
        l.resize(600., 700., 1., (0., 0.));
        l.set_count(120);
        let mut h = History::default();
        for i in 0..90 {
            l.y = l.top(i);
            h.record(l.bookmark());
        }
        assert_eq!(h.back.len(), 64);
        l.resize(600., 700., 2., (0., 0.));
        l.y = l.top(99);
        let b = l.bookmark();
        assert_eq!(l.current(), 99);
        let back = h.step(false, b).unwrap();
        assert_eq!(back.index, 89);
        assert_eq!(h.step(true, back), Some(b));
        h.step(false, b);
        h.record(back);
        assert_eq!(h.available(), (true, false));
        assert_eq!(Bookmark::decode(b.encode()), Some(b));
        assert!(Bookmark::decode((0, 0., 0., f32::NAN)).is_none());
        assert!(l.fit_zoom(0) < 1.);
    }

    #[test]
    fn jumping_before_an_export_error_does_not_evict_the_last_image() {
        let mut l = Layout::new();
        l.resize(600., 640., 1., (0., 0.));
        l.set_count(40);
        l.y = l.top(6) + 70.;
        let mut pages = BTreeMap::from([(6, "last valid page")]);
        l.y = l.top(32);
        let (first, end) = l.cache_span(&pages);
        pages.retain(|&i, _| i >= first.saturating_sub(1) && i <= end + 1);
        assert_eq!(pages.get(&6), Some(&"last valid page"));
        pages.insert(32, "fixed preview");
        assert_eq!(l.cache_span(&pages), (32, 32));
    }

    #[test]
    fn compile_error_keeps_current_position_and_limits_scroll_to_rendered_pages() {
        let mut l = Layout::new();
        l.resize(600., 640., 1., (0., 0.));
        l.set_count(40);
        let mut pages = BTreeMap::from([(6, ()), (7, ())]);
        l.y = l.top(6) + 57.;
        let pos = l.bookmark();
        l.clamp_cached(&pages);
        assert_eq!(l.bookmark(), pos);
        l.y = l.max_y();
        l.clamp_cached(&pages);
        assert_eq!(l.current(), 7);
        l.resize(380., 700., 1.5, (0., 0.));
        l.y = 0.;
        l.clamp_cached(&pages);
        assert_eq!(l.current(), 6);
        pages.clear();
        l.clamp_cached(&pages);
        assert_eq!(l.current(), 6);
    }

    #[test]
    fn visible_span_excludes_gaps_and_limits_tiny_pages() {
        let mut l = Layout::new();
        l.resize(120., 5., 1., (0., 0.));
        l.set_count(100_000);
        l.set_size(0, PageSize { w: 100., h: 20. });
        l.set_size(2, PageSize { w: 100., h: 45. });
        l.y = 30.;
        assert!(l.visible_span().is_none());
        assert!(l.neighbor(true, 100, 0).is_none());
        l.y = 64.;
        l.height = 60.;
        let (first, end) = l.visible_span().unwrap();
        assert_eq!((first.index, first.top, end), (2, 6., 2));
        l.height = 1200.;
        let (first, end) = l.visible_span().unwrap();
        assert_eq!((first.index, end, l.visible().count()), (2, 25, 24));
        assert_eq!(l.visible_pair(25, 100, 0), Some(2));
        assert_eq!(l.visible_pair(2, 100, 0), Some(3));
        assert_eq!(l.visible_pair(26, 100, 0), None);
    }

    #[test]
    fn reverse_jump_ignores_blank_space_and_checks_strip_edges() {
        let mut strips = vec![
            Strip {
                rows: 0..40,
                image: vec![255u8; 40 * 100 * 4],
            },
            Strip {
                rows: 40..100,
                image: vec![255; 60 * 100 * 4],
            },
        ];
        strips[1].image[50 * 4] = 32;
        let hit = |x, y| {
            ink_at(&strips, 100, PageSize { w: 100., h: 100. }, x, y, |img| {
                Some(img.as_slice())
            })
        };
        assert!(hit(50., 39.));
        assert!(!hit(50., 80.));
        assert!(!hit(2., 40.));
        assert!(!hit(-1., 0.));
    }
    #[test]
    fn one_page_mode_uses_the_number_shown_in_the_toolbar() {
        let mut l = sample();
        l.y = l.top(6) - 88.;
        assert_eq!(l.bookmark().index, 5);
        assert_eq!(l.current(), 6);
        assert_eq!(l.single_page(), 7);
    }

    #[test]
    fn hidden_position_restores_zoom_and_manual_scroll_even_after_repagination() {
        let mut l = sample();
        l.resize(620., 800., 2., (0., 0.));
        l.x = 240.;
        l.y = l.top(7) + 640.;
        let bookmark = l.bookmark();
        let mut restored = sample();
        restored.resize(620., 800., bookmark.zoom, (0., 0.));
        restored.restore(bookmark);
        assert!((restored.y - l.y).abs() < 0.01);
        assert!((restored.x - l.x).abs() < 0.01);
        restored.set_count(2);
        restored.restore(bookmark);
        assert!(restored.visible().any(|r| r.index == 1));
        assert!(restored.y <= restored.max_y());
    }

    #[test]
    fn only_one_neighbor_in_scroll_direction_within_budget() {
        let mut l = sample();
        assert_eq!(l.neighbor(true, 600, 0), Some(1));
        assert_eq!(l.neighbor(false, 600, 0), None);
        assert_eq!(l.neighbor(true, 600, MAX_CACHE - 128), None);
        assert_eq!(l.visible_pair(0, 600, 0), None);
        l.y = l.top(12) + 380.;
        assert_eq!(l.visible_pair(12, 600, 0), Some(13));
        assert_eq!(l.visible_pair(13, 600, 0), Some(12));
        assert_eq!(l.visible_pair(3, 600, 0), None);
        assert_eq!(l.visible_pair(12, 600, MAX_CACHE - 1), None);
        assert_eq!(l.visible_pair(12, 3072, 0), None);
        assert_eq!(l.neighbor(true, 600, 0), Some(14));
        assert_eq!(l.neighbor(false, 600, 0), Some(11));
        l.y = l.max_y();
        assert_eq!(l.neighbor(true, 600, 0), None);
    }
    #[test]
    fn long_mixed_document_reindexes_only_on_page_size_changes() {
        let mut l = Layout::new();
        l.resize(620., 800., 1., (0., 0.));
        l.set_count(1200);
        for i in 0..l.total {
            l.set_size(
                i,
                PageSize {
                    w: 600.,
                    h: if i % 2 == 0 { 800. } else { 400. },
                },
            );
        }
        assert_eq!(l.top(1000), GAP + 610000.);
        l.set_size(1, PageSize { w: 600., h: 800. });
        assert_eq!(l.top(1000), GAP + 610400.);
        l.jump(1198, 240., 100.);
        assert_eq!(l.visible().next().unwrap().index, 1197);
        l.set_count(100);
        l.clamp();
        assert_eq!(l.visible().last().unwrap().index, 99);
        assert!(l.size(101) == l.size(0));
        l.resize(620., 800., 2., (0., 0.));
        assert_eq!(l.top(100), GAP + 121800.);
    }
    #[test]
    fn always_follow_centers_typing_clicks_and_manual_reveals() {
        use CursorSync::*;
        let mut l = sample();
        for action in [Follow, Click, Reveal, DoubleClick] {
            assert_eq!(action.auto_center(false), action == DoubleClick);
            l.y = l.top(5) + 20.;
            l.reveal_at(5, 120., 130., action.auto_center(true));
            assert_eq!(
                l.hit(l.left() + 120., l.height * 0.5),
                Some((5, 120., 130.))
            );
        }
    }

    #[test]
    fn explicit_centering_is_repeatable_and_respects_document_edges() {
        let mut l = sample();
        l.jump(8, 80., 350.);
        let before = l.y;
        l.jump(8, 80., 380.);
        assert_eq!(l.y, before, "visible text stays put during Follow");
        for page in [8, 8, 27, 3] {
            l.reveal_at(page, 80., 350., true);
            let (index, _, y) = l.hit(l.left() + 80., l.height * 0.5).unwrap();
            assert!((y - 350.).abs() < 0.01);
            assert_eq!(index, page);
            l.y += 55.;
        }
        l.reveal_at(0, 50., 1., true);
        assert_eq!(l.y, 0.);
        l.reveal_at(l.total - 1, 50., 799., true);
        assert_eq!(l.y, l.max_y());
    }
    #[test]
    fn mixed_pages_source_coordinates_are_reversible() {
        let mut l = sample();
        l.jump(11, 42., 350.);
        let y = l.top(11) - l.y + 350.;
        assert_eq!(l.hit(l.left() + 42., y), Some((11, 42., 350.)));
        l.resize(620., 800., 2., (105., y));
        let (page, x, py) = l.hit(105., y).unwrap();
        assert_eq!(page, 11);
        assert!((x - 95.).abs() < 0.05 && (py - 350.).abs() < 0.05);
        l.jump(3, 510., 200.);
        assert!(l.visible().any(|p| p.index == 3));
    }
    #[test]
    fn page_gaps_margins_and_viewport_bounds() {
        let mut l = sample();
        assert!(l.hit(12., 5.).is_none() && l.hit(1., 80.).is_none());
        l.y = 785.;
        assert!(l.hit(32., 29.).is_none());
        assert_eq!(l.hit(32., 45.), Some((1, 22., 10.)));
        l.y = 1e8;
        l.clamp();
        assert_eq!(l.visible().last().unwrap().index, 39);
        l.total = 1;
        l.clamp();
        assert!(l.y <= 20.);
        l.total = 0;
        l.clamp();
        assert!(l.visible().next().is_none());
    }
    #[test]
    fn conflicting_coordinates_are_not_a_cursor_target() {
        assert_eq!(parse_jump(b"jump,1 20 30,1 20 30", 0), Some((0, 20., 30.)));
        assert_eq!(parse_jump(b"jump,1 20 30,1 20 40", 0), None);
        assert_eq!(parse_jump(b"jump,1 0 0,3 1 1", 1), None);
        assert_eq!(parse_jump(b"jump,1 0 0,3 1 1,2 9 2", 1), Some((1, 9., 2.)));
    }

    #[test]
    fn nearest_valid_jump_tracks_the_reading_page() {
        let msg = b"jump,2 11 20,8 nan 4,8 -3 5,9 2 17,12 6 12";
        assert_eq!(parse_jump(msg, 7), Some((8, 2., 17.)));
        assert_eq!(parse_jump(msg, 0), Some((1, 11., 20.)));
        assert_eq!(parse_jump(msg, 11), Some((11, 6., 12.)));
    }

    #[test]
    fn paused_preview_accepts_only_explicit_jumps() {
        use CursorSync::*;
        for click_only in [false, true] {
            assert!(!Follow.allowed(false, click_only));
            assert!(!Click.allowed(false, click_only));
            assert!(Reveal.allowed(false, click_only));
            assert!(Reveal.allowed(true, click_only));
            assert!(DoubleClick.allowed(false, click_only));
            assert!(DoubleClick.allowed(true, click_only));
            assert!(Click.allowed(true, click_only));
            assert_eq!(Follow.allowed(true, click_only), !click_only);
        }
    }

    #[test]
    fn rapid_source_clicks_keep_the_marker_visible() {
        let start = Instant::now();
        let mut marker = CursorMarker::default();
        let mut selecting = None;
        for i in 1..=15usize {
            let key = (i, i / 3);
            let sync = CursorSync::selection(&mut selecting, key, true).unwrap();
            assert_eq!(CursorSync::selection(&mut selecting, key, false), None);
            marker.prepare(sync);
            let now = start + Duration::from_millis(80 * i as u64);
            let hit = (0, 10. + (i / 3) as f32, 20.);
            assert!(marker.show(hit, now));
            assert_eq!(marker.frames(now, 800.).count(), i.min(5));
            assert_eq!(marker.frames(now, 800.).last(), Some((hit, 2., 0x66bab7ff)));
        }
        let end = start + Duration::from_millis(1600);
        assert_eq!(
            marker.frames(end - Duration::from_millis(1), 800.).count(),
            1
        );
        assert_eq!(marker.frames(end, 800.).count(), 0);
    }

    #[test]
    fn clicking_selected_text_needs_no_separate_release_event() {
        let mut selecting = None;
        for id in 1..=3 {
            assert_eq!(
                CursorSync::selection(&mut selecting, (id, 7), true),
                Some(CursorSync::Click)
            );
        }
    }

    #[test]
    fn dragging_typing_and_remote_selections_do_not_replay_clicks() {
        let mut selecting = None;
        for (key, local_pending, expected) in [
            ((1, 7), false, Some(CursorSync::Follow)),
            ((2, 7), true, Some(CursorSync::Click)),
            ((2, 7), true, None),
            ((2, 8), true, Some(CursorSync::Follow)),
            ((2, 8), false, None),
            ((2, 9), false, Some(CursorSync::Follow)),
            ((3, 1), false, Some(CursorSync::Follow)),
        ] {
            assert_eq!(
                CursorSync::selection(&mut selecting, key, local_pending),
                expected
            );
        }
    }

    #[test]
    fn continuous_typing_does_not_repeat_the_animation() {
        let start = Instant::now();
        let mut marker = CursorMarker::default();
        marker.show((0, 0., 20.), start);
        for i in 1..=30 {
            let now = start + Duration::from_millis(i * 80);
            marker.prepare(CursorSync::Follow);
            marker.show((0, i as f32, 20.), now);
            assert_eq!(marker.frames(now, 800.).count(), usize::from(i < 5));
        }
        let now = start + Duration::from_secs(3);
        marker.show((0, 40., 20.), now);
        assert_eq!(marker.frames(now, 800.).count(), 1);
    }

    #[test]
    fn reveal_same_position_and_stop_requesting_frames() {
        let mut marker = CursorMarker::default();
        let now = Instant::now();
        for i in 0..2 {
            marker.prepare(CursorSync::Reveal);
            assert!(marker.show((1, 30., 50.), now + Duration::from_millis(i * 100)));
        }
        assert_eq!(
            marker
                .frames(now + Duration::from_millis(210), 700.)
                .count(),
            2
        );
        assert_eq!(
            marker
                .frames(now + Duration::from_millis(500), 700.)
                .count(),
            0
        );
    }

    #[test]
    fn tinymist_ripple_scales_with_pane_and_fades_linearly() {
        let mid = Duration::from_millis(200);
        assert_eq!(ripple(Duration::ZERO, 800.), Some((2., 255)));
        assert_eq!(ripple(mid, 800.), Some((22., 129)));
        assert_eq!(ripple(mid, 1200.), Some((32., 129)));
        assert!(ripple(Duration::from_millis(400), 800.).is_none());
        assert!(ripple(Duration::from_secs(60), 800.).is_none());
    }

    #[test]
    fn previous_clicks_stay_on_their_own_pages_until_expiry() {
        let mut marker = CursorMarker::default();
        let t = Instant::now();
        for i in 0..50 {
            marker.prepare(CursorSync::Click);
            assert!(marker.show((i, 20., 10.), t + Duration::from_millis(i as u64)));
        }
        let now = t + Duration::from_millis(100);
        assert_eq!(marker.frames(now, 800.).count(), 32);
        assert_eq!(marker.frames(now, 800.).next().unwrap().0, (18, 20., 10.));
        assert_eq!(
            marker.frames(t + Duration::from_millis(449), 800.).count(),
            0
        );
    }

    #[test]
    fn only_finite_one_based_jumps() {
        assert_eq!(parse_jump(b"jump,12 32 57.2", 0), Some((11, 32., 57.2)));
        for v in [
            "jump,0 13 42",
            "jump,1 nan 42",
            "jump,1 44 inf",
            "new,abc",
            "jump,100001 0 1",
        ] {
            assert!(parse_jump(v.as_bytes(), 0).is_none(), "{v}");
        }
    }
    #[test]
    fn svg_has_expected_pixel_order_and_bounds() {
        let svg = STANDARD.encode(br##"<svg xmlns="http://www.w3.org/2000/svg" width="595pt" height="842pt" viewBox="0 0 595 842"><path fill="#ef2626" d="M0 0 H595 V842 H0 Z"/></svg>"##);
        let b = rasterize(&svg, 600, None).unwrap();
        assert_eq!(&b.bgra[0..4], &[38, 38, 239, 255]);
        assert_eq!(b.size, PageSize { w: 595., h: 842. });
        assert_eq!(b.width, 600);
        assert_eq!(b.height, 850);
        assert_eq!(b.bgra.len(), 600 * 850 * 4);
        assert!(b.bgra.len() < MAX_CACHE);
        assert!(rasterize("invalid!", 400, None).is_err());
        assert!(rasterize(&STANDARD.encode("not SVG"), 400, None).is_err());
    }

    fn svg(body: &str) -> String {
        STANDARD.encode(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="120pt" height="240pt" viewBox="0 0 120 240">{body}</svg>"#))
    }

    fn text_groups(shift: f32, color: &str, d: &str) -> String {
        let mut body = String::new();
        for i in 0..10 {
            let x = 12.12109375 + shift + (i % 5) as f32 * 16.2;
            let y = if i < 5 { 36.578125 } else { 47.123046875 };
            body.push_str(&format!(r##"<g transform="matrix(1 0 0 -1 {x} {y})"><use xlink:href="#g1" x="0" y="0" fill="{color}" fill-rule="nonzero"/><use xlink:href="#g1" x="4.5234375" y="0" fill="{color}" fill-rule="nonzero"/></g>"##));
        }
        svg(&format!(
            r##"{body}<defs><symbol id="g1" overflow="visible"><path d="{d}"/></symbol></defs>"##
        ))
    }
    #[test]
    fn shifted_viewbox_does_not_use_untransformed_outlines() {
        let base = String::from_utf8(
            STANDARD
                .decode(text_groups(0., "#000000", "M0 0h8v8Z"))
                .unwrap(),
        )
        .unwrap();
        for (replacement, accepted) in [
            ("0 0 120 240", true),
            ("5 0 120 240", false),
            ("0 0 240 480", false),
        ] {
            let xml = base.replace("0 0 120 240", replacement);
            let doc = usvg::roxmltree::Document::parse(&xml).unwrap();
            assert_eq!(PageSource::read(&doc).unwrap().unit_viewbox, accepted);
        }
    }

    #[test]
    fn reflow_reuses_outlines_at_fractional_origins() {
        let path = "M0 0Q1 8 4 10L5 2Z";
        let page = |s| text_groups(s, "#000000", path);
        for width in [81, 203, 512] {
            let mut before = rasterize(&page(0.), width, None).unwrap();
            let sc = before.scene.as_mut().unwrap();
            let Layers::Parsed(nodes) = &sc.layers else {
                panic!()
            };
            sc.layers = Layers::Indexed(
                nodes
                    .iter()
                    .map(|n| rows(n, width as f32 / sc.size.w, sc.height as usize))
                    .collect(),
            );
            for shift in [0.375, 2.060546875, 0.9] {
                let prev = before.scene.as_deref().unwrap();
                let now = rasterize(&page(shift), width, Some((prev, &before.bgra))).unwrap();
                assert!(now.patched);
                let current = now.scene.as_deref().unwrap();
                assert_eq!(current.outlines.len(), 1);
                if let Some(old) = prev.outlines.get("g1") {
                    assert!(Arc::ptr_eq(old, &current.outlines["g1"]));
                }
                let reference = rasterize(&page(shift), width, None).unwrap();
                assert!(reference.bgra == now.bgra);
                before = now;
            }
            for after in [
                text_groups(1., "#aabbcc", path),
                text_groups(2., "#000000", "M0 0h8v8Z"),
            ] {
                let got = rasterize(
                    &after,
                    width,
                    Some((before.scene.as_deref().unwrap(), &before.bgra)),
                )
                .unwrap();
                assert!(got.bgra == rasterize(&after, width, None).unwrap().bgra);
            }
        }
    }

    fn compare(before: &str, after: &str, width: u32, expect_reuse: bool) {
        let previous = rasterize(before, width, None).unwrap();
        let prior = previous
            .scene
            .as_deref()
            .map(|s| (s, previous.bgra.as_slice()));
        let full = rasterize(after, width, None).unwrap();
        let result = rasterize(after, width, prior).unwrap();
        assert_eq!(
            result.reused,
            expect_reuse,
            "width={width}, nodes={:?}, old={}, new={}",
            previous.scene.as_deref().map(|s| match &s.layers {
                Layers::Parsed(v) => v.len(),
                Layers::Indexed(v) => v.len(),
            }),
            before.len(),
            after.len()
        );
        assert_eq!(result.bgra.len(), full.bgra.len());
        let different = result.bgra.iter().zip(&full.bgra).position(|(x, y)| x != y);
        assert_eq!(different, None, "first mismatched byte at width {width}");
    }

    #[test]
    fn dark_rows_handle_partial_blocks_and_overlapping_photos() {
        let mut data = vec![255; 11 * 2 * 4];
        darken(
            &mut data,
            11,
            PageSize { w: 11., h: 2. },
            &[[4., 0., 7., 1.], [1., 0., 6., 1.], [9., 0., 22., 1.]],
        );
        assert!(dark_paper(&data[..4]));
        assert!(white(&data[4..28]));
        assert!(dark_paper(&data[28..36]));
        assert!(white(&data[36..44]));
        assert!(dark_paper(&data[44..]));
        assert!(!dark_paper(&data));
    }

    #[test]
    fn dark_paper_preserves_image_pixels_and_transforms_ink() {
        let page = svg(r#"<path fill="black" d="M10 5h10v10h-10Z"/>
            <g transform="translate(20 30)"><image width="20" height="20"
            xlink:href="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGN4aCIBAAMnAS6wVi8zAAAAAElFTkSuQmCC"/></g>"#);
        let normal = super::rasterize(&page, 240, None).unwrap();
        let dark = render_page(&page, 240, None, true).unwrap();
        let pixel = |b: &Bitmap, x: usize, y: usize| {
            let at: usize = (240 * y + x) * 4;
            <[u8; 4]>::try_from(&b.bgra[at..at + 4]).unwrap()
        };
        assert_eq!(pixel(&normal, 0, 0), [255; 4]);
        assert_eq!(pixel(&dark, 0, 0), [17, 17, 17, 255]);
        assert_eq!(pixel(&dark, 30, 20), [238, 238, 238, 255]);
        assert_eq!(pixel(&normal, 60, 80), [24, 52, 225, 255]);
        assert_eq!(pixel(&dark, 60, 80), pixel(&normal, 60, 80));
    }

    #[test]
    fn strips_survive_edits_and_move_out_of_the_way_of_new_ink() {
        for dark in [false, true] {
            check_strip_updates(dark);
        }
    }

    fn check_strip_updates(dark: bool) {
        let mut old: Vec<Strip<Arc<Vec<u8>>>> = Vec::new();
        let mut prior = None;
        for (i, y) in [25, 22, 61, 61, 28].into_iter().enumerate() {
            let page = svg(&format!(
                r##"<path fill="#ffffff" d="M0 0h120v240H0Z"/>
                <path fill="blue" d="M9 198h50v15H9Z"/>
                <path fill="red" d="M9 {y}h50v10H9Z"/><defs/>"##
            ));
            let mut b = render_page(&page, 360, prior.as_deref(), dark).unwrap();
            let pieces = b
                .strips(
                    &old,
                    |v| Some(v.as_slice()),
                    |_, _, data| Ok(Arc::new(data)),
                )
                .unwrap();
            let full = render_page(&page, 360, None, dark).unwrap();
            assert!(
                pieces
                    .iter()
                    .flat_map(|p| p.image.iter())
                    .eq(full.bgra.iter())
            );
            match i {
                0 => assert_eq!(pieces[0].rows.end, 192),
                1 => {
                    assert!(!Arc::ptr_eq(&pieces[0].image, &old[0].image));
                    assert!(Arc::ptr_eq(&pieces[1].image, &old[1].image));
                }
                2 => assert_eq!(pieces[0].rows.end, 216),
                3 => assert!(
                    pieces
                        .iter()
                        .zip(&old)
                        .all(|(a, b)| Arc::ptr_eq(&a.image, &b.image))
                ),
                _ => {}
            }
            prior = b.scene;
            old = pieces;
        }
    }

    #[test]
    fn repeated_edits_shrink_the_upload_without_seams() {
        let mut old: Vec<Strip<Arc<Vec<u8>>>> = Vec::new();
        let mut previous = None;
        let mut uploads = Vec::new();
        for i in 0..5 {
            let page = svg(&format!(
                r##"<path fill="#ffffff" d="M0 0h120v240H0Z"/><path fill="#123456" d="M{} 27h12v5h-12Z"/><defs/>"##,
                i + 1
            ));
            let mut b = super::rasterize(&page, 360, previous.as_deref()).unwrap();
            b.scene.as_mut().unwrap().provisional = i > 0;
            let mut uploaded = 0;
            let parts = b
                .strips(
                    &old,
                    |v| Some(v.as_slice()),
                    |_, _, data| {
                        uploaded += data.len();
                        Ok(Arc::new(data))
                    },
                )
                .unwrap();
            uploads.push(uploaded);
            let full = super::rasterize(&page, 360, None).unwrap();
            assert!(
                parts
                    .iter()
                    .flat_map(|s| s.image.iter())
                    .eq(full.bgra.iter())
            );
            for pair in parts.windows(2) {
                let cut = pair[0].rows.end;
                assert!(white(&full.bgra[(cut - 2) * 360 * 4..(cut + 2) * 360 * 4]));
            }
            previous = b.scene;
            old = parts;
        }
        assert!(uploads[2] > 0 && uploads[2] * 2 < uploads[1], "{uploads:?}");
        assert_eq!(uploads[2], uploads[4]);
    }

    #[test]
    fn strip_above_a_figure_does_not_copy_the_figure() {
        let page = |x: usize| {
            svg(&format!(
                r##"
            <path d="M{x} 36h18v7H{x}Z" fill="#005ca2"/>
            <path d="M4 54h110v88H4Z" fill="#881144"/>
            <defs/>"##
            ))
        };
        let mut old = super::rasterize(&page(1), 360, None).unwrap();
        let strips = old
            .strips(
                &[],
                |v: &Arc<Vec<u8>>| Some(v.as_slice()),
                |_, _, pixels| Ok(Arc::new(pixels)),
            )
            .unwrap();
        assert!(strips[0].rows.end <= 162);
        let mut new = super::rasterize(&page(12), 360, old.scene.as_deref()).unwrap();
        assert!(new.patched);
        assert!(new.bgra.len() < 360 * 4 * 162);
        let mut bytes = 0;
        let output = new
            .strips(
                &strips,
                |v| Some(v.as_slice()),
                |_, _, pixels| {
                    bytes += pixels.len();
                    Ok(Arc::new(pixels))
                },
            )
            .unwrap();
        assert!(bytes > 0 && bytes <= 360 * 4 * 162);
        assert!(Arc::ptr_eq(&output[1].image, &strips[1].image));
        let full = super::rasterize(&page(12), 360, None).unwrap();
        assert!(
            output
                .iter()
                .flat_map(|s| s.image.iter())
                .eq(full.bgra.iter())
        );
    }

    #[test]
    fn invisible_edits_keep_the_image() {
        let page = |x| {
            svg(&format!(
                r##"
            <path d="M{x} 10h10v10H{x}Z" fill="#123456"/>
            <path d="M0 0h60v80H0Z" fill="#778899"/>
            <defs/>"##
            ))
        };
        let mut a = super::rasterize(&page(5), 320, None).unwrap();
        let strips = a
            .strips(&[], |v: &Vec<u8>| Some(v.as_slice()), |_, _, data| Ok(data))
            .unwrap();
        let mut b = super::rasterize(&page(7), 320, a.scene.as_deref()).unwrap();
        assert!(b.reused && !b.changed.is_empty());
        let output = b
            .strips(
                &strips,
                |v| Some(v.as_slice()),
                |_, _, _| panic!("unexpected upload"),
            )
            .unwrap();
        let full = super::rasterize(&page(7), 320, None).unwrap();
        assert!(
            output
                .iter()
                .flat_map(|s| s.image.iter())
                .eq(full.bgra.iter())
        );
    }

    #[test]
    fn control_points_beyond_the_ink_do_not_change_curve_clipping() {
        let shape = |x, y, angle| {
            STANDARD.encode(format!(
                r##"
            <svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
                 width="120pt" height="180pt" viewBox="0 0 120 180">
            <g transform="translate({x}.237 {y}.7) rotate({angle})">
              <use xlink:href="#a" fill="#84005e"/>
            </g>
            <defs><symbol id="a" overflow="visible">
              <path d="M-4 -2c6 41 17 29 30 0L11 13Z"/>
            </symbol></defs></svg>"##
            ))
        };
        for w in [81, 233, 490] {
            compare(&shape(16, 134, 283), &shape(33, 157, 300), w, true);
        }
        let curve = |x| {
            svg(&format!(
                r##"
            <path d="M{x} 10c6 100 17 29 30 0L11 13Z" fill="#221100"/>
            <defs/>"##
            ))
        };
        compare(&curve(11), &curve(24), 360, true);
        let a = super::rasterize(&curve(11), 360, None).unwrap();
        let b = super::rasterize(&curve(24), 360, a.scene.as_deref()).unwrap();
        assert!(b.bgra.len() >= 360 * 4 * 330);
    }

    #[test]
    fn local_edits_preserve_every_pixel() {
        let page = |x: i32, color: &str, width: i32| {
            svg(&format!(
                r##"
            <rect width="120" height="240" fill="#fffbdc"/>
            <path d="M5 12h49v30H5Z" fill="blue"/>
            <g transform="translate({x} 70.75)"><use xlink:href="#glyph" fill="{color}"/></g>
            <path stroke="#000" stroke-width="{width}" d="M8 80L105 83"/>
            <rect width="120" height="30" y="85" fill="#ee88ee" fill-opacity=".25"/>
            <path d="M2 180h100v28H2Z" fill="#991100"/>
            <defs><symbol id="glyph" overflow="visible"><path d="M2 0L28 25L10 31Z"/></symbol></defs>"##
            ))
        };
        let first = page(15, "red", 2);
        for width in [125, 320, 699] {
            compare(&first, &page(70, "blue", 5), width, true);
            compare(&first, &page(15, "red", 6), width, true);
            compare(&first, &first, width, true);
        }
        let resolved = |d: &str| {
            svg(&format!(
                r##"<use xlink:href="#a" y="25"/><defs><symbol id="a" overflow="visible"><path d="{d}"/></symbol></defs>"##
            ))
        };
        compare(
            &resolved("M5 5h20v12z"),
            &resolved("M5 5h12v10z"),
            384,
            true,
        );
        let empty = svg("");
        let text = svg(r#"<path d="M7 86h75v14H7Z" fill="red"/>"#);
        compare(&text, &empty, 411, true);
        compare(&empty, &text, 411, true);
    }

    fn check_patch(before: &str, after: &str, should_patch: bool) {
        let old = rasterize(before, 357, None).unwrap();
        let prior = old.scene.as_deref().map(|s| (s, old.bgra.as_slice()));
        let b = rasterize(after, 357, prior).unwrap();
        let reference = rasterize(after, 357, None).unwrap();
        assert_eq!(b.patched, should_patch);
        assert!(b.bgra == reference.bgra);
    }

    #[test]
    fn changes_in_glyph_definitions_and_overlapping_ink() {
        let glyph = |id: &str, d: &str| {
            format!(r#"<symbol id="{id}" overflow="visible"><path d="{d}"/></symbol>"#)
        };
        let a = glyph("g123", "M0 0h6v9H0Z");
        let b = glyph("g456", "M0 0L10 0L4 9Z");
        let line = |id: &str, x: usize| {
            format!(
                r##"<g transform="translate({x} 77.113)"><g transform="scale(1 -1)"><use xlink:href="#{id}" x="1" y="0" fill="#ce064a" fill-rule="nonzero"/></g></g>"##
            )
        };
        let page = |line: &str, defs: &str| {
            svg(&format!(
                r##"<path fill="#ffffff" d="M0 0h120v240H0Z"/><g transform="translate(4 17)"><use xlink:href="#g123" fill="#00f"/></g>{line}<path stroke="#022" stroke-width="2" d="M7 75L110 73"/><path fill="#cfa" d="M5 191h90v13H5Z"/><defs>{defs}</defs>"##
            ))
        };
        let one = page(&line("g123", 12), &a);
        let two = page(&line("g456", 23), &format!("{b}{a}"));
        let none = page("", &a);
        check_patch(&one, &two, true);
        check_patch(&two, &one, true);
        check_patch(&one, &none, true);
        check_patch(&none, &two, true);
        check_patch(
            &one,
            &page(&line("g123", 12), &glyph("g123", "M1 1h3v4H1Z")),
            false,
        );
        check_patch(&one, &page(&line("g456", 13), &a), false);
        check_patch(&one, &page(&line("g123", 17), &format!("{a}{a}")), false);
    }

    #[test]
    fn unsafe_to_splice_or_out_of_budget_uses_normal_rendering() {
        let page = |body: &str| {
            svg(&format!(
                r##"<path fill="#ffffff" d="M0 0h120v240H0Z"/>{body}<defs/>"##
            ))
        };
        let first = page(r#"<path fill="blue" d="M1 31h8v9H1Z"/>"#);
        for body in [
            r#"<style>path{fill:red}</style><path d="M1 31h8v9H1Z"/>"#,
            r#"<g opacity=".2"><path fill="red" d="M1 31h8v9H1Z"/></g>"#,
            r#"<path fill="red" id="outside" d="M1 31h8v9H1Z"/>"#,
            r#"<path fill="red" d="M1 1h118v238H1Z"/>"#,
        ] {
            check_patch(&first, &page(body), false);
        }
        let wide = page(&r#"<path fill="red" d="M1 31h8v9H1Z"/>"#.repeat(33));
        check_patch(&first, &wide, false);
    }

    #[test]
    fn dense_page_reuses_ink_even_when_many_small_groups_move() {
        let page = |dx: usize, count: usize, glyph: &str| {
            let mut s = String::from(r##"<path fill="#ffffff" d="M0 0h120v240H0Z"/>"##);
            // The repeated glyphs exceed the parsed scene budget. An unchanged
            // line and two translucent paths overlap the moving groups.
            for y in 0..100 {
                s.push_str(&format!(r#"<g transform="translate(3 {})">"#, 2 * y));
                for x in 0..42 {
                    s.push_str(&format!(r##"<use x="{x}" xlink:href="#g1"/>"##));
                }
                s.push_str("</g>");
            }
            s.push_str(r##"<path fill="#0055ee" fill-opacity=".5" d="M5 84h70v4H5Z"/>"##);
            for i in 0..count {
                s.push_str(&format!(
                    r##"<g transform="translate({} {})"><use xlink:href="#g1"/></g>"##,
                    i % 60 + dx,
                    85 + i / 60
                ));
            }
            s.push_str(&format!(r##"<path fill="#ff2200" fill-opacity=".5" d="M5 87h67v6H5Z"/><defs><symbol id="g1" overflow="visible"><path d="{glyph}"/></symbol></defs>"##));
            svg(&s)
        };
        let d = "M0 0h1v3H0Z";
        let a = page(2, 180, d);
        let b = page(3, 183, d);
        check_patch(&a, &b, true);
        check_patch(&b, &page(0, 0, d), true);
        check_patch(&a, &page(2, 180, "M0 0h2v1H0Z"), false);
        check_patch(&a, &page(4, 310, d), false);
        compare(&a, &b, 384, true);
    }

    #[test]
    fn full_render_for_effects_reflow_and_resizes() {
        let page = svg(r#"<rect width="20" height="20"/>"#);
        let effects = svg(r#"<g opacity="0.4"><rect width="40" height="10"/></g>"#);
        let clipped = svg(
            r##"<use xlink:href="#a"/><defs><symbol id="a"><path d="M1 1h10v15z"/></symbol></defs>"##,
        );
        compare(&page, &clipped, 300, false);
        compare(&page, &effects, 300, false);
        compare(&effects, &page, 300, false);
        compare(
            &page,
            &svg(r#"<rect width="120" height="230" fill="blue"/>"#),
            300,
            false,
        );
        let a = rasterize(&page, 360, None).unwrap();
        let b = rasterize(&page, 420, Some((a.scene.as_deref().unwrap(), &a.bgra))).unwrap();
        assert!(!b.reused);
        assert!(b.bgra == rasterize(&page, 420, None).unwrap().bgra);
    }
}
