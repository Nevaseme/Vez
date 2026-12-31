// SPDX-License-Identifier: GPL-3.0-or-later
//! Optional, bounded reader for the single-layout tsvr v0 stream.
//! Only group translations and simple LTR text are interpreted. No archived
//! pointers, font data, SVG or paths from the socket are passed to a renderer.
use super::{Bitmap, FrameHistory, MAX_SVG, PageSource, Scene};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

type Id = [u8; 16];
type Point = (usize, f32, f32);
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_NODES: usize = 8192;
// Temporary offsets only, at most 256 KiB on x64.
const MAX_WIRE_NODES: usize = 32 * 1024;

pub fn skip_result(
    rendered: u64,
    latest: u64,
    count: usize,
    current: usize,
    has_image: bool,
    skipped: bool,
) -> bool {
    // Skip one intervening result per page. Continuous typing must still
    // produce visible progress, but never restore a superseded layout.
    rendered != latest && (count == 0 || has_image && (current != count || !skipped))
}

#[derive(Clone)]
struct Entry {
    x: f32,
    y: f32,
    id: Id,
}
#[derive(Clone)]
struct Glyph {
    id: u32,
    x: f32,
}
#[derive(Clone)]
struct Run {
    text: String,
    // One entry per source scalar. A ligature shares its measured origin.
    glyphs: Vec<Glyph>,
    end: f32,
    style: Option<[u8; 12]>,
    aligned: bool,
    joined: bool,
}
enum Node {
    Group(Vec<Entry>),
    Text(Arc<Run>),
    Other,
}
impl Node {
    fn charge(&self) -> usize {
        128 + match self {
            Self::Group(v) => v.capacity() * size_of::<Entry>(),
            Self::Text(r) => r.text.capacity() + r.glyphs.capacity() * size_of::<Glyph>(),
            Self::Other => 0,
        }
    }
}
struct Leaf {
    at: Entry,
    text: Option<Arc<Run>>,
}
pub struct Sheet {
    epoch: Arc<()>,
    pub index: usize,
    pub total: usize,
    size: (f32, f32),
    leaves: Vec<Leaf>,
}

pub enum Jump {
    Ready(Option<Arc<Sheet>>),
    Request,
    Pending,
}

#[derive(Default)]
pub struct Store {
    epoch: Arc<()>,
    entries: HashMap<Id, Node>,
    pub history: FrameHistory,
    snapshot: Option<Arc<Sheet>>,
    pending_jump: Option<(Point, Instant)>,
    bytes: usize,
    pub focus: usize,
    pub sparse: bool,
    invalid: bool,
}

// Relative offsets are measured from the containing field. All referenced
// arrays must precede their owner. Never allocate from an unchecked count.
struct Body<'a>(&'a [u8]);
impl<'a> Body<'a> {
    fn bytes<const N: usize>(&self, i: usize) -> Option<[u8; N]> {
        self.0.get(i..i + N)?.try_into().ok()
    }
    fn number(&self, i: usize) -> Option<f32> {
        let v = f32::from_le_bytes(self.bytes(i)?);
        (v.abs() <= 1_000_000.).then_some(v)
    }
    fn back(&self, i: usize, len: usize, limit: usize) -> Option<usize> {
        let p = i.checked_add_signed(i32::from_le_bytes(self.bytes(i)?) as isize)?;
        (p.checked_add(len)? <= limit.min(i)).then_some(p)
    }
    fn array(
        &self,
        i: usize,
        stride: usize,
        limit: usize,
        max: usize,
    ) -> Option<std::ops::Range<usize>> {
        let n = u32::from_le_bytes(self.bytes(i + 4)?) as usize;
        if n > max {
            return None;
        }
        if n == 0 {
            return Some(0..0);
        }
        let len = n.checked_mul(stride)?;
        let start = self.back(i, len, limit)?;
        Some(start..start + len)
    }
    fn string(&self, i: usize, limit: usize) -> Option<&'a str> {
        std::str::from_utf8(self.0.get(self.array(i, 1, limit, 16384)?)?).ok()
    }
    fn text(&self, i: usize, limit: usize) -> Option<Run> {
        let shape = self.back(i, 28, limit)?;
        let content = self.back(i + 4, 16, limit)?;
        if self.string(shape + 8, limit)? != "ltr" {
            return None;
        }
        let text = self.string(content, limit)?;
        let glyphs = self.array(content + 8, 20, limit, 4096)?;
        let count = text.chars().count();
        let physical = glyphs.len() / 20;
        let joined = count != physical;
        if physical == 0 || !(physical..=4096).contains(&count) || (joined && !text.is_ascii()) {
            return None;
        }
        let mut end = 0f32;
        let mut result = Vec::with_capacity(physical);
        let mut decimal = true;
        let mut binary = true;
        let last = glyphs.end;
        for g in glyphs.step_by(20) {
            let dx = self.number(g)?;
            let advance = self.number(g + 8)?;
            let trailing_space = g + 20 == last && dx == 0. && advance == 0. && text.ends_with(' ');
            if (advance <= 0. && !trailing_space)
                || self.number(g + 4)? != 0.
                || self.number(g + 12)? != 0.
            {
                return None;
            }
            // Preserve integral thousandths, or exact binary advances used by
            // fonts such as Yu Mincho. Never mix the two rounding rules.
            let step = (advance * 1000.).round() / 1000.;
            decimal &= dx == 0. && (step - advance).abs() < 0.000002;
            binary &= dx == 0. && (advance * 2048.).fract() == 0.;
            result.push(Glyph {
                id: u32::from_le_bytes(self.bytes(g + 16)?),
                x: end + dx,
            });
            end = if decimal {
                ((end + step) * 1000.).round() / 1000.
            } else {
                end + advance
            };
            if end > 100_000. {
                return None;
            }
        }
        let style = (|| {
            let styles = self.array(shape + 16, 12, limit, 1)?;
            if styles.len() != 12
                || self.0[styles.start] != 0
                || self.string(styles.start + 4, limit)? != "#000"
                || self.number(shape + 24)? <= 0.
            {
                return None;
            }
            let mut key = [0; 12];
            key[..8].copy_from_slice(&self.0[shape..shape + 8]);
            key[8..].copy_from_slice(&self.0[shape + 24..shape + 28]);
            Some(key)
        })();
        if joined {
            result = Run::ligature_positions(text.as_bytes(), &result)?;
        }
        Some(Run {
            text: text.into(),
            glyphs: result,
            aligned: !joined && (decimal || (binary && end <= 4096.)),
            joined,
            end,
            style,
        })
    }
    fn entry(&self, i: usize) -> Option<Entry> {
        Some(Entry {
            x: self.number(i)?,
            y: self.number(i + 4)?,
            id: self.bytes(i + 8)?,
        })
    }
}
impl Store {
    pub fn jump(&mut self, pos: Option<Point>, now: Instant) -> Jump {
        let pending = self.pending_jump.take();
        let Some(pos) = pos else {
            return Jump::Ready(None);
        };
        let sheet = self.page(pos.0);
        if sheet.is_some() || !self.sparse || pos.0 >= self.history.pages.len() / 24 {
            return Jump::Ready(sheet);
        }
        // A full snapshot covers every page. Coalesce clicks while waiting
        // and choose the window only when the snapshot arrives.
        if let Some((_, sent)) = pending
            && now.duration_since(sent) < Duration::from_secs(2)
        {
            self.pending_jump = Some((pos, sent));
            return Jump::Pending;
        }
        self.pending_jump = Some((pos, now));
        Jump::Request
    }

    pub fn resume_jump(&mut self, raw: &[u8]) -> Option<Point> {
        let (pos, _) = self.pending_jump?;
        let (pages, _) = FrameHistory::layout_body(raw.strip_prefix(b"new,")?)?;
        if pages != self.history.pages {
            return None;
        }
        self.focus = pos.0;
        Some(pos)
    }

    // Scheduling and vector lookup share the same validated 24-byte page
    // records. Even cursor-only frames may retire vector ids.
    pub fn apply(&mut self, raw: &[u8]) -> bool {
        let reset = raw.starts_with(b"new,");
        if reset {
            *self = Self {
                focus: self.focus,
                ..Self::default()
            }
        }
        let Some((body, pages, empty)) = raw
            .strip_prefix(b"new,")
            .or_else(|| raw.strip_prefix(b"diff-v1,"))
            .and_then(|body| {
                FrameHistory::layout_body(body).map(|(pages, empty)| (body, pages, empty))
            })
        else {
            *self = Self {
                invalid: true,
                ..Self::default()
            };
            return false;
        };
        let repeated = self.history.record(pages, empty && !reset);
        if !repeated {
            self.snapshot = None;
            self.pending_jump = None;
        }
        if !self.invalid && self.merge(body, pages.len()).is_none() {
            *self = Self {
                invalid: true,
                history: std::mem::take(&mut self.history),
                ..Self::default()
            };
        }
        repeated
    }
    // On large frames, index offsets only for the lifetime of this packet.
    // Decode the current page first. No socket buffer survives this function.
    fn retain_window(
        &mut self,
        b: &Body<'_>,
        items: std::ops::Range<usize>,
        limit: usize,
    ) -> Option<std::collections::HashSet<Id>> {
        // The record bounds were checked by Body::array. Sort offsets
        // instead of allocating a hash entry for each off-screen vector.
        let mut offsets: Vec<_> = items.step_by(48).collect();
        let key = |&i: &usize| &b.0[i..i + 16];
        offsets.sort_unstable_by_key(key);
        if offsets
            .windows(2)
            .any(|pair| key(&pair[0]) == key(&pair[1]))
        {
            return None;
        }
        let pages = &self.history.pages;
        let last = (pages.len() / 24).checked_sub(1)?;
        let index = self.history.preferred().unwrap_or(self.focus).min(last);
        let mut keep = std::collections::HashSet::new();
        // A document is usually opened at either end or at a saved position.
        let mut left = MAX_NODES;
        'pages: for p in [
            index,
            index.saturating_sub(1),
            (index + 1).min(last),
            0,
            last,
        ] {
            let mut todo = vec![Body(pages).bytes::<16>(24 * p)?];
            while let Some(id) = todo.pop() {
                if !keep.insert(id) {
                    continue;
                }
                if let Ok(at) = offsets.binary_search_by(|i| key(i).cmp(&id)) {
                    let i = offsets[at];
                    if b.0[i + 16] == 6 {
                        // An expensive neighbor must not discard a complete
                        // focused page. A missing group prevents partial use.
                        let Some(refs) = b.array(i + 20, 24, limit, left) else {
                            keep.remove(&id);
                            break 'pages;
                        };
                        left -= refs.len() / 24;
                        for offset in refs.step_by(24) {
                            todo.push(b.bytes::<16>(offset + 8)?);
                        }
                    }
                } else if let Some(Node::Group(refs)) = self.entries.get(&id) {
                    if refs.len() > left {
                        keep.remove(&id);
                        break 'pages;
                    }
                    left -= refs.len();
                    todo.extend(refs.iter().map(|e| e.id));
                }
            }
        }
        self.entries.retain(|id, _| keep.contains(id));
        self.bytes = self.entries.values().map(Node::charge).sum();
        self.sparse = true;
        Some(keep)
    }
    fn merge(&mut self, body: &[u8], page_bytes: usize) -> Option<()> {
        let n = body.len();
        let b = Body(body);
        let end = n - 132 - page_bytes;
        // Validated v0 trailer: vector table at -36, retired ids at -72.
        // Item records contain a 16-byte id and a 32-byte tagged value.
        let items = b.array(n - 36, 48, end, MAX_WIRE_NODES)?;
        if !items.is_empty() && items.end + 8 != end {
            return None;
        }
        let limit = if items.is_empty() { end } else { items.start };
        for i in b.array(n - 72, 16, limit, 65536)?.step_by(16) {
            if let Some(old) = self.entries.remove(&b.bytes::<16>(i)?) {
                self.bytes -= old.charge();
            }
        }
        // Images and fonts can dominate the wire size but are never stored.
        // Window only when the decoded index runs out of nodes or bytes.
        let mut keep = if self.entries.len() + items.len() / 48 > MAX_NODES {
            Some(self.retain_window(&b, items.clone(), limit)?)
        } else {
            None
        };
        let mut remaining = MAX_BYTES;
        for i in items.clone().step_by(48) {
            let id = b.bytes::<16>(i)?;
            if keep.as_ref().is_some_and(|ids| !ids.contains(&id)) {
                continue;
            }
            let node = match body[i + 16] {
                6 => {
                    let refs = b.array(i + 20, 24, limit, MAX_NODES)?;
                    let children = refs
                        .step_by(24)
                        .map(|p| b.entry(p))
                        .collect::<Option<Vec<_>>>()?;
                    Node::Group(children)
                }
                4 => b
                    .text(i + 20, limit)
                    .map_or(Node::Other, |r| Node::Text(Arc::new(r))),
                _ => Node::Other,
            };
            let cost = node.charge();
            if keep.is_none() && (cost > remaining || self.bytes + cost > MAX_BYTES) {
                let ids = self.retain_window(&b, items.clone(), limit)?;
                // Work discarded by the first pass must not exhaust the
                // focused page's budget. There is at most one such transition.
                remaining = MAX_BYTES;
                let needed = ids.contains(&id);
                keep = Some(ids);
                if !needed {
                    continue;
                }
            }
            remaining = remaining.checked_sub(cost)?;
            self.bytes += cost;
            if let Some(old) = self.entries.insert(id, node) {
                self.bytes -= old.charge()
            }
            if self.bytes > MAX_BYTES || self.entries.len() > MAX_NODES {
                return None;
            }
        }
        Some(())
    }
    // Only explicit jumps look beyond the viewport. Visit one page at a
    // time without displacing the hot page or retaining a second index.
    pub fn find_cell(&mut self, hint: &CellHint) -> Option<Point> {
        let active = self.snapshot.take();
        let found = self.scan_cells(hint);
        self.snapshot = active;
        found
    }
    fn scan_cells(&mut self, hint: &CellHint) -> Option<Point> {
        let mut found = None;
        let mut budget = MAX_NODES * 16;
        for index in 0..(self.history.pages.len() / 24) {
            if let Some(s) = self.page(index) {
                budget = budget.checked_sub(s.leaves.len() + 1)?;
                s.match_cells(hint, &mut found)?;
            }
        }
        found
    }
    pub fn page(&mut self, index: usize) -> Option<Arc<Sheet>> {
        if self.invalid {
            return None;
        }
        if let Some(s) = &self.snapshot
            && s.index == index
        {
            return Some(s.clone());
        }
        let pages = &self.history.pages;
        let record = Body(pages.chunks_exact(24).nth(index)?);
        let size = (record.number(16)?, record.number(20)?);
        if size.0 <= 0. || size.1 <= 0. {
            return None;
        }
        let mut leaves = Vec::new();
        let mut budget = MAX_NODES;
        self.visit(record.bytes(0)?, 0., 0., 0, &mut budget, &mut leaves)?;
        let sheet = Arc::new(Sheet {
            epoch: self.epoch.clone(),
            index,
            total: pages.len() / 24,
            size,
            leaves,
        });
        self.snapshot = Some(sheet.clone());
        Some(sheet)
    }
    fn visit(
        &self,
        id: Id,
        x: f32,
        y: f32,
        depth: usize,
        left: &mut usize,
        out: &mut Vec<Leaf>,
    ) -> Option<()> {
        if depth > 16 || *left == 0 {
            return None;
        }
        *left -= 1;
        match self.entries.get(&id)? {
            Node::Group(items) => {
                for child in items {
                    self.visit(child.id, x + child.x, y + child.y, depth + 1, left, out)?;
                }
            }
            node => out.push(Leaf {
                at: Entry { x, y, id },
                text: match node {
                    Node::Text(r) => {
                        // Shared strings can appear many times on a single page.
                        *left = left.checked_sub(r.glyphs.len().div_ceil(8))?;
                        Some(r.clone())
                    }
                    _ => None,
                },
            }),
        }
        Some(())
    }
}

// A missing jump can mean either another document or a non-printing
// expression. Coalesce briefly; never exclude a chapter by its path.
#[derive(Default)]
pub struct Probes {
    first: Option<std::time::Instant>,
    last: Option<std::time::Instant>,
}
impl Probes {
    pub fn sent(&mut self, now: std::time::Instant, same: bool) {
        if !same
            || self
                .last
                .is_none_or(|t| now.duration_since(t).as_millis() >= 1000)
        {
            self.first = Some(now);
        }
        self.last = Some(now);
    }
    pub fn reply(&mut self) {
        *self = Self::default()
    }
    pub fn wait(&self, now: std::time::Instant) -> bool {
        matches!((self.first,self.last),(Some(a),Some(b)) if a!=b && now.duration_since(a).as_millis()>=150 && now.duration_since(b).as_millis()<1000)
    }
}

#[derive(Default, Clone)]
pub struct Click {
    pub words: Vec<String>,
    pub neighbors: [Option<String>; 2],
    pub offset: usize,
    pub same_row: usize,
}

pub struct CellHint {
    text: String,
    glyph: usize,
    before: String,
    after: String,
}

// Tinymist reports the position of a text node's first glyph. Keep
// the source displacement in Unicode scalars, not bytes or UTF-16.
struct SourceSpan {
    text: String,
    offset: usize,
    math: bool,
}

impl SourceSpan {
    fn matches(&self, source: char, glyph: char) -> bool {
        if source == glyph {
            return true;
        }
        if !self.math {
            return false;
        }
        // Typst's default math italic Latin letters, including Planck h.
        match source {
            'h' => glyph == 'ℎ',
            'A'..='Z' => glyph as u32 == '𝐴' as u32 + (source as u32 - 'A' as u32),
            'a'..='z' => glyph as u32 == '𝑎' as u32 + (source as u32 - 'a' as u32),
            '-' => glyph == '−',
            _ => false,
        }
    }
}

pub struct Hint {
    span: Option<SourceSpan>,
    quoted_row: bool,
    pub cover: Option<CoverHint>,
    left: Vec<char>,
    right: Vec<char>,
}
impl Hint {
    fn continues(&self) -> bool {
        self.right.first().is_some_and(|c| !c.is_whitespace())
    }

    fn has_context(&self) -> bool {
        self.left
            .iter()
            .chain(&self.right)
            .filter(|c| c.is_alphanumeric())
            .take(6)
            .count()
            == 6
    }

    // Mirror jump_from_cursor's preference for text before the caret.
    // A truncated window must not be mistaken for the start of a node.
    fn literal(&mut self) {
        use typst_syntax::{LinkedNode, Side, SyntaxKind as K};
        let mut source: String = self.left.iter().rev().collect();
        let cursor = source.len();
        source.extend(&self.right);
        let tree = typst_syntax::parse(&source);
        let root = LinkedNode::new(&tree);
        let Some(node) = [Side::Before, Side::After]
            .into_iter()
            .filter_map(|side| root.leaf_at(cursor, side))
            .find(|node| matches!(node.kind(), K::Text | K::MathText))
        else {
            return;
        };
        let range = node.range();
        if !(range.start..=range.end).contains(&cursor) {
            return;
        }
        let math = node.kind() == K::MathText;
        if range.start != 0 || self.left.len() < Self::WINDOW {
            // Keep the same prefix as the caret moves inside a long node.
            let text = &source[range.clone()];
            let end = text
                .char_indices()
                .nth(Self::WINDOW)
                .map_or(text.len(), |p| p.0);
            self.span = Some(SourceSpan {
                text: text[..end].to_owned(),
                offset: source[range.start..cursor].chars().count(),
                math,
            });
        }
        // Adjacent words and spaces are useful context. Stop where that
        // literal correspondence ends, regardless of the enclosing markup.
        let (mut start, mut end) = (range.start, range.end);
        if !math && let Some(parent) = node.parent() {
            start = parent.range().start;
            for child in parent.children() {
                let r = child.range();
                if matches!(child.kind(), K::Text | K::Space) {
                    if r.start == end {
                        end = r.end;
                    }
                } else if r.end <= range.start {
                    start = r.end;
                } else if r.start >= range.end {
                    break;
                }
            }
        }
        self.left.truncate(source[start..cursor].chars().count());
        self.right.truncate(source[cursor..end].chars().count());
    }

    const WINDOW: usize = 96;

    // Mouse positions are carets between characters, not glyphs. Resolve
    // non-printing heading markers and closing delimiters without moving
    // the source caret. The wire position and the local hint must agree.
    pub fn clicked(
        column: u32,
        left: impl Iterator<Item = char>,
        right: impl Iterator<Item = char>,
    ) -> (u32, Self) {
        let mut line: Vec<char> = left
            .take(256)
            .take_while(|c| !matches!(c, '\n' | '\r'))
            .collect();
        line.reverse();
        let caret = line.len();
        line.extend(right.take(256).take_while(|c| !matches!(c, '\n' | '\r')));
        let mut pos = caret;
        if caret == column as usize {
            let start = line.iter().take_while(|c| c.is_whitespace()).count();
            let markers = line[start..].iter().take_while(|&&c| c == '=').count();
            let sep = start + markers;
            if markers > 0
                && line.get(sep).is_some_and(|c| c.is_whitespace())
                && let Some(first) = line[sep..].iter().position(|c| !c.is_whitespace())
            {
                let title = sep + first;
                let end = line.iter().rposition(|c| !c.is_whitespace()).unwrap();
                pos = caret.clamp(title, end);
            }
        }
        if caret > 0
            && line[caret - 1] == '"'
            && line[..caret - 1].contains(&'|')
            && line[caret..]
                .iter()
                .all(|c| c.is_whitespace() || matches!(c, ',' | ')' | ';'))
        {
            pos = caret - 1;
        }
        let hint = Self::new(
            line[..pos].iter().rev().copied(),
            line[pos..].iter().copied(),
        );
        (column - caret as u32 + pos as u32, hint)
    }

    // Some helpers take one quoted row per argument and split it at '|'.
    // Tinymist has no source span for the resulting string fragments.
    pub fn cell(&self) -> Option<CellHint> {
        if !self.quoted_row {
            return None;
        }
        fn edge(c: &char) -> bool {
            matches!(c, '|' | '"' | '~')
        }
        let i = self.left.iter().position(edge)?;
        let j = self.right.iter().position(edge)?;
        if self.left[i] != '|' && self.right[j] != '|' {
            return None;
        }
        let text: String = self.left[..i]
            .iter()
            .rev()
            .chain(&self.right[..j])
            .collect();
        let leading = text.chars().take_while(|c| c.is_whitespace()).count();
        let text = text.trim();
        if text.is_empty() || i < leading || i - leading > text.chars().count() {
            return None;
        }
        fn neighbor(side: &[char], at: usize) -> &[char] {
            if side[at] != '|' {
                return &[][..];
            }
            let rest = &side[at + 1..];
            &rest[..rest.iter().position(edge).unwrap_or(rest.len())]
        }
        let before = neighbor(&self.left, i).iter().rev().collect::<String>();
        let after = neighbor(&self.right, j).iter().collect::<String>();
        let (before, after) = (before.trim(), after.trim());
        if before.is_empty() && after.is_empty() {
            return None;
        }
        Some(CellHint {
            text: text.to_owned(),
            glyph: i - leading,
            before: before.to_owned(),
            after: after.to_owned(),
        })
    }
    pub fn new(left: impl Iterator<Item = char>, right: impl Iterator<Item = char>) -> Self {
        // Never cross a source line. Only table rows can extend past WINDOW.
        let mut before = left.take_while(|c| !matches!(c, '\n' | '\r'));
        let mut after = right.take_while(|c| !matches!(c, '\n' | '\r'));
        let mut left: Vec<_> = before.by_ref().take(16).collect();
        let mut right: Vec<_> = after.by_ref().take(16).collect();
        let mut quoted_row = false;
        if left.contains(&'|') || right.contains(&'|') {
            for (side, iter) in [
                (&mut left, &mut before as &mut dyn Iterator<Item = char>),
                (&mut right, &mut after),
            ] {
                if !side.contains(&'"') {
                    for c in iter.take(240) {
                        side.push(c);
                        if c == '"' {
                            break;
                        }
                    }
                }
            }
            quoted_row = left.contains(&'"') && right.contains(&'"');
        }
        let mut hint = Self {
            left,
            right,
            quoted_row,
            cover: None,
            span: None,
        };
        if !quoted_row {
            hint.left
                .extend(before.take(Self::WINDOW.saturating_sub(hint.left.len())));
            hint.right
                .extend(after.take(Self::WINDOW.saturating_sub(hint.right.len())));
            hint.left.truncate(Self::WINDOW);
            hint.right.truncate(Self::WINDOW);
            hint.literal();
            hint.left.truncate(16);
            hint.right.truncate(16);
        }
        hint
    }
}
impl Run {
    // The wire provides advances and glyph ids but no reliable caret stops
    // within a ligature. Accept complete standard Latin f-ligatures only.
    // Partial substitutions or conflicting ids leave the run unindexed.
    fn ligature_positions(mut text: &[u8], glyphs: &[Glyph]) -> Option<Vec<Glyph>> {
        let mut positions = Vec::with_capacity(text.len());
        // One small table on the stack for ASCII and five additional clusters.
        const ASCII: usize = 128;
        let mut ids = [0; ASCII + 5];
        for glyph in glyphs {
            let (key, n) = match text {
                [] | [b'f', b'f', b'f', ..] => return None,
                [b'f', b'f', b'i', ..] => (ASCII, 3),
                [b'f', b'f', b'l', ..] => (ASCII + 1, 3),
                [b'f', b'f', ..] => (ASCII + 2, 2),
                [b'f', b'i', ..] => (ASCII + 3, 2),
                [b'f', b'l', ..] => (ASCII + 4, 2),
                [c, ..] if c.is_ascii() => (*c as usize, 1),
                _ => return None,
            };
            if ids[key] == 0 {
                if glyph.id == 0 || ids.contains(&glyph.id) {
                    return None;
                }
                ids[key] = glyph.id;
            } else if ids[key] != glyph.id {
                return None;
            }
            positions.extend(std::iter::repeat_n(glyph.clone(), n));
            text = &text[n..];
        }
        text.is_empty().then_some(positions)
    }

    fn offset(&self, hint: &Hint) -> Result<Option<(usize, f32)>, ()> {
        let count = self.glyphs.len();
        if count < 3 || self.text.chars().count() != count {
            return Ok(None);
        }
        // Common lines fit on the stack. A wrapped paragraph can contain
        // hundreds of runs and should not allocate once per candidate.
        let mut local = ['\0'; 96];
        let long;
        let chars: &[char] = if count <= local.len() {
            for (out, c) in local.iter_mut().zip(self.text.chars()) {
                *out = c;
            }
            &local[..count]
        } else {
            long = self.text.chars().collect::<Vec<_>>();
            &long
        };
        let mut best = 0;
        let mut found = None;
        for i in 0..=chars.len() {
            let left = i.min(hint.left.len());
            let right = (chars.len() - i).min(hint.right.len());
            if left + right < 3
                || !chars[i - left..i].iter().rev().eq(&hint.left[..left])
                || chars[i..i + right] != hint.right[..right]
            {
                continue;
            }
            if left + right > best {
                best = left + right;
                found = Some((i, self.glyphs.get(i).map_or(self.end, |g| g.x)));
            } else if left + right == best {
                found = None;
            }
        }
        if best > 0 && found.is_none() {
            return Err(());
        }
        Ok(found)
    }
}

// Cache either the verified positions of one source span or the matching
// part of one printed line. Neither mapping extends across markup.
pub enum Anchor {
    Span {
        first: u32,
        text: String,
        points: Vec<Point>,
    },
    Line(LineAnchor),
}

impl Anchor {
    pub fn moved(&self, hint: &Hint, column: u32) -> Option<Point> {
        match self {
            Self::Line(line) => line.moved(hint, column),
            Self::Span {
                first,
                text,
                points,
            } => {
                let span = hint.span.as_ref()?;
                let offset = column.checked_sub(*first)? as usize;
                if span.offset != offset || span.text != *text {
                    return None;
                }
                points.get(offset).copied()
            }
        }
    }
}

pub struct LineAnchor {
    origin: Point,
    run: Arc<Run>,
    column: u32,
    glyph: usize,
}
impl LineAnchor {
    fn moved(&self, hint: &Hint, column: u32) -> Option<Point> {
        // This run already has a verified one-to-one glyph mapping. Check
        // only the expected UTF-8 boundary rather than scanning every offset.
        // Do not extrapolate a cached displacement across markup.
        let delta = column as i64 - self.column as i64;
        if delta > hint.left.len() as i64 || -delta > hint.right.len() as i64 {
            return None;
        }
        let i = usize::try_from(self.glyph as i64 + delta).ok()?;
        let n = self.run.glyphs.len();
        // At a soft wrap the cached line knows only the left half of the
        // boundary. Let the sheet check the first glyph on the next line.
        if i > n || (i == n && hint.continues()) || hint.quoted_row {
            return None;
        }
        let left = i.min(hint.left.len());
        let right = (n - i).min(hint.right.len());
        let text = &self.run.text;
        let at = if i == n {
            text.len()
        } else {
            text.char_indices().nth(i)?.0
        };
        if left + right < 3
            || !text[..at]
                .chars()
                .rev()
                .take(left)
                .eq(hint.left[..left].iter().copied())
            || !text[at..]
                .chars()
                .take(right)
                .eq(hint.right[..right].iter().copied())
        {
            return None;
        }
        let x = self.run.glyphs.get(i).map_or(self.run.end, |g| g.x);
        Some((self.origin.0, self.origin.1 + x, self.origin.2))
    }
}

#[path = "live_hit_test.rs"]
mod hit_test;
#[path = "live_cover.rs"]
mod cover;
pub use cover::CoverHint;

// A glyph number is meaningful only for one font and size. Learn its SVG
// reference from an already rendered line at the same origin. Never insert
// socket strings into XML. Any ambiguity requests an authoritative export.
type Dictionary<'a> = HashMap<u32, &'a str>;
pub(super) const TRANSFORM: &str = "<g transform=\"matrix(1 0 0 -1 ";
pub(super) const USE: &str = "<use xlink:href=\"#";
pub(super) const BLACK: &str = "\" y=\"0\" fill=\"#000000\" fill-rule=\"nonzero\"/>";
fn position(x: f32, y: f32) -> (i32, i32) {
    ((x * 1000.).round() as i32, (y * 1000.).round() as i32)
}
fn group_pos(group: &str) -> Option<(i32, i32)> {
    let (xy, _) = group.strip_prefix(TRANSFORM)?.split_once(")\">")?;
    let (x, y) = xy.split_once(' ')?;
    Some(position(x.parse().ok()?, y.parse().ok()?))
}
fn read_glyphs<'a>(group: &'a str, run: &Run, ids: &mut Dictionary<'a>) -> Option<()> {
    // Shared cursor positions must never become duplicate SVG outlines.
    if run.joined {
        return None;
    }
    let (_, mut uses) = group.split_once(")\">")?;
    for (letter, g) in run.text.chars().zip(&run.glyphs) {
        if letter == ' ' {
            continue;
        }
        let (id, rest) = uses.strip_prefix(USE)?.split_once("\" x=\"")?;
        let (x, rest) = rest.split_once(BLACK)?;
        if !id.starts_with('g')
            || id.len() > 65
            || !id.bytes().all(|b| b.is_ascii_alphanumeric())
            || !(0.0..=0.001).contains(&(x.parse::<f32>().ok()? - g.x).abs())
            || ids.insert(g.id, id).is_some_and(|old| old != id)
        {
            return None;
        }
        uses = rest;
    }
    (uses == "</g>").then_some(())
}
fn write_group(group: &str, run: &Run, ids: &Dictionary<'_>) -> Option<String> {
    use std::fmt::Write as _;
    if run.joined {
        return None;
    }
    let (prefix, _) = group.split_once(")\">")?;
    let mut s = format!("{prefix})\">");
    for (letter, g) in run.text.chars().zip(&run.glyphs) {
        if letter == ' ' {
            continue;
        }
        let id = ids.get(&g.id)?;
        write!(&mut s, "{USE}{id}\" x=\"{}{BLACK}", g.x).ok()?;
    }
    s.push_str("</g>");
    Some(s)
}
impl Sheet {
    fn replace_line(&self, old: &Sheet, source: &PageSource) -> Option<PageSource> {
        if !Arc::ptr_eq(&self.epoch, &old.epoch)
            || self.index != old.index
            || self.size != old.size
            || self.total != old.total
        {
            return None;
        }
        if self.leaves.len() != old.leaves.len() {
            return self.reflow(old, source);
        }
        let mut changed = None;
        for (a, b) in old.leaves.iter().zip(&self.leaves) {
            if a.at.x != b.at.x || a.at.y != b.at.y {
                return self.reflow(old, source);
            }
            if a.at.id != b.at.id {
                if changed.is_some() {
                    return self.reflow(old, source);
                }
                changed = Some((a, b));
            }
        }
        let (a, b) = changed?;
        let left = a.text.as_ref()?;
        let right = b.text.as_ref()?;
        let style = left.style?;
        if !right.aligned || right.style != Some(style) {
            return None;
        }
        let mut groups = HashMap::new();
        for (i, part) in source.parts.iter().enumerate() {
            if let Some(pos) = group_pos(part) {
                groups
                    .entry(pos)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(i));
            }
        }
        let at = position(a.at.x, a.at.y);
        let index = (*groups.get(&at)?)?;
        if old
            .leaves
            .iter()
            .filter(|l| position(l.at.x, l.at.y) == at)
            .count()
            != 1
        {
            return None;
        }
        let original = &source.parts[index];
        let mut ids = Dictionary::new();
        read_glyphs(original, left, &mut ids)?;
        let covered = |ids: &Dictionary<'_>| {
            right
                .text
                .chars()
                .zip(&right.glyphs)
                .all(|(c, g)| c == ' ' || ids.contains_key(&g.id))
        };
        if !covered(&ids) {
            groups.remove(&at);
            for leaf in &old.leaves {
                let Some(run) = leaf.text.as_ref().filter(|r| r.style == Some(style)) else {
                    continue;
                };
                let Some(Some(i)) = groups.remove(&position(leaf.at.x, leaf.at.y)) else {
                    continue;
                };
                let mut extra = Dictionary::new();
                if read_glyphs(&source.parts[i], run, &mut extra).is_some() {
                    for (k, id) in extra {
                        if ids.insert(k, id).is_some_and(|v| v != id) {
                            return None;
                        }
                    }
                }
                if covered(&ids) {
                    break;
                }
            }
        }
        let replacement = write_group(original, right, &ids)?;
        if replacement == **original
            || replacement.len() > MAX_SVG / 4
            || source.parts.iter().map(|s| s.len()).sum::<usize>() - original.len()
                + replacement.len()
                > MAX_SVG
        {
            return None;
        }
        let mut updated = source.clone();
        updated.parts[index] = replacement.into();
        Some(updated)
    }

    // Line wrapping can split a single line into hundreds of short runs.
    // Splice only a contiguous, unambiguous sequence of verified black text.
    // Never infer new outlines, move a shape, or insert source text into XML.
    fn reflow(&self, old: &Sheet, source: &PageSource) -> Option<PageSource> {
        let same =
            |(a, b): (&Leaf, &Leaf)| a.at.id == b.at.id && a.at.x == b.at.x && a.at.y == b.at.y;
        let start = old
            .leaves
            .iter()
            .zip(&self.leaves)
            .take_while(|&p| same(p))
            .count();
        let tail = old.leaves[start..]
            .iter()
            .rev()
            .zip(self.leaves[start..].iter().rev())
            .take_while(|&p| same(p))
            .count();
        let before = &old.leaves[start..old.leaves.len() - tail];
        let after = &self.leaves[start..self.leaves.len() - tail];
        if before.is_empty()
            || after.is_empty()
            || before.len().max(after.len()) > 256
            || before.len().max(after.len()) == 1
        {
            return None;
        }
        let mut groups = HashMap::new();
        for (i, part) in source.parts.iter().enumerate() {
            if let Some(p) = group_pos(part) {
                groups.entry(p).and_modify(|v| *v = None).or_insert(Some(i));
            }
        }
        let first = (*groups.get(&position(before[0].at.x, before[0].at.y))?)?;
        let mut styles: HashMap<_, Dictionary<'_>> = HashMap::new();
        let mut templates = HashMap::new();
        let mut used = std::collections::HashSet::new();
        let mut budget = MAX_SVG;
        for (i, leaf) in before.iter().enumerate() {
            let key = position(leaf.at.x, leaf.at.y);
            if *groups.get(&key)? != Some(first + i) || !used.insert(key) {
                return None;
            }
            let run = leaf.text.as_ref()?;
            let part = source.parts.get(first + i)?;
            read_glyphs(part, run, styles.entry(run.style?).or_default())?;
            templates.insert(leaf.at.id, part.as_ref());
        }
        // Avoid moving text at the same origin as a second layer.
        for leaf in old.leaves[..start]
            .iter()
            .chain(&old.leaves[old.leaves.len() - tail..])
        {
            if used.contains(&position(leaf.at.x, leaf.at.y)) {
                return None;
            }
        }
        for (i, part) in source.parts.iter().enumerate() {
            if !(first..first + before.len()).contains(&i) {
                budget = budget.checked_sub(part.len())?;
            }
        }
        let mut parts = Vec::with_capacity(after.len());
        used.clear();
        for leaf in after {
            let (x, y) = (leaf.at.x, leaf.at.y);
            if !(0.0..self.size.0).contains(&x)
                || !(0.0..self.size.1).contains(&y)
                || !used.insert(position(x, y))
            {
                return None;
            }
            let run = leaf.text.as_ref()?;
            let ids = styles.get(&run.style?)?;
            // The wire uses f32 translations summed through nested groups.
            // Even one ULP (236.65001 vs 236.65) can change antialiasing.
            // Keep exact SVG origins. For new ones accept only exact grid points.
            let mut group = if let Some(index) = groups.get(&position(x, y)) {
                let (prefix, _) = source.parts[(*index)?].split_once(")\">")?;
                format!("{prefix})\">")
            } else {
                if (x * 1024.).fract() != 0. || (y * 1024.).fract() != 0. {
                    return None;
                }
                format!("{TRANSFORM}{x} {y})\">")
            };
            if let Some(template) = templates.get(&leaf.at.id) {
                // Preserve fractional glyph spacing for unchanged runs.
                group.push_str(template.split_once(")\">")?.1);
            } else if run.aligned {
                group = write_group(&group, run, ids)?;
            } else {
                return None;
            }
            budget = budget.checked_sub(group.len())?;
            parts.push(Arc::<str>::from(group));
        }
        let mut next = source.clone();
        next.parts.splice(first..first + before.len(), parts);
        Some(next)
    }

    pub fn patch(self: &Arc<Self>, previous: &Scene, width: u32) -> Option<Bitmap> {
        if previous.width != width
            || (previous.size.w - self.size.0).abs() > 0.001
            || (previous.size.h - self.size.1).abs() > 0.001
        {
            return None;
        }
        let sheet = previous.sheet.as_ref()?;
        if Arc::ptr_eq(self, sheet) {
            return None;
        }
        let source = self.replace_line(sheet, previous.source.as_ref()?)?;
        let (mut current, (bgra, changed)) =
            source.update(None, previous, &super::render_options())?;
        current.source = Some(source);
        current.sheet = Some(self.clone());
        current.provisional = true;
        Some(Bitmap {
            dark: false,
            size: current.size,
            width,
            height: current.height,
            scene: Some(Box::new(current)),
            reused: true,
            changed,
            patched: true,
            bgra,
        })
    }
}

#[cfg(test)]
#[path = "live_delta_tests.rs"]
mod tests;
