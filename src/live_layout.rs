// SPDX-License-Identifier: GPL-3.0-or-later
//! Page geometry, reading position, gestures and source cursor synchronization.
use super::{GAP, MAX_CACHE, MAX_PAGES};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn tinymist_ripple_scales_with_pane_and_fades_linearly() {
        let mid = Duration::from_millis(200);
        assert_eq!(ripple(Duration::ZERO, 800.), Some((2., 255)));
        assert_eq!(ripple(mid, 800.), Some((22., 129)));
        assert_eq!(ripple(mid, 1200.), Some((32., 129)));
        assert!(ripple(Duration::from_millis(400), 800.).is_none());
        assert!(ripple(Duration::from_secs(60), 800.).is_none());
    }
}
