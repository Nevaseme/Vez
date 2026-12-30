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
impl Sheet {
    // Only follow an unchanged, unique line on the same sheet and socket epoch.
    pub fn reading_shift(&self, old: &Sheet, center: f32, radius: f32) -> Option<f32> {
        if self.index != old.index || !Arc::ptr_eq(&self.epoch, &old.epoch) || self.size != old.size
        {
            return None;
        }
        let line = old
            .leaves
            .iter()
            .filter(|l| {
                (l.at.y - center).abs() <= radius
                    && l.text
                        .as_ref()
                        .is_some_and(|r| r.text.trim().chars().take(6).count() == 6)
            })
            .min_by(|a, b| (a.at.y - center).abs().total_cmp(&(b.at.y - center).abs()))?;
        let same = |l: &&Leaf| l.at.id == line.at.id && (l.at.x - line.at.x).abs() < 0.1;
        if old.leaves.iter().filter(same).nth(1).is_some() {
            return None;
        }
        let mut matches = self.leaves.iter().filter(same);
        let dy = matches.next()?.at.y - line.at.y;
        (matches.next().is_none() && dy.abs() <= radius).then_some(dy)
    }

    fn em(run: &Run) -> f32 {
        run.style.map_or(10., |style| {
            f32::from_le_bytes(style[8..12].try_into().unwrap()).clamp(4., 48.)
        })
    }
    fn glyph_at(leaf: &Leaf, run: &Run, x: f32, y: f32) -> Option<usize> {
        let dx = x - leaf.at.x;
        let em = Self::em(run);
        if !(0.0..run.end).contains(&dx)
            || !(leaf.at.y - 0.95 * em..=leaf.at.y + 0.24 * em).contains(&y)
        {
            return None;
        }
        let mut index = run.glyphs.iter().rposition(|g| g.x <= dx).unwrap_or(0);
        // A reverse click belongs to the start of the shared glyph.
        while run.joined && index > 0 && run.glyphs[index - 1].x == run.glyphs[index].x {
            index -= 1;
        }
        run.text
            .chars()
            .nth(index)
            .filter(|c| !c.is_whitespace())
            .map(|_| index)
    }
    pub fn text_at(&self, x: f32, y: f32) -> bool {
        self.leaves.iter().any(|l| {
            l.text
                .as_ref()
                .is_some_and(|r| Self::glyph_at(l, r, x, y).is_some())
        })
    }

    pub fn nearby(&self, x: f32, y: f32) -> Click {
        let mut runs: Vec<_> = self
            .leaves
            .iter()
            .filter_map(|leaf| {
                let run = leaf.text.as_ref()?;
                let em = Self::em(run);
                // A text origin is a baseline. Rank the ink above it, especially
                // in dense rows where the preceding baseline may be closer.
                let dy = (leaf.at.y - 0.35 * em - y).abs();
                if dy > 36. {
                    return None;
                }
                let dx = (leaf.at.x - x).max(x - leaf.at.x - run.end).max(0.);
                let s = run.text.trim();
                if s.is_empty() {
                    return None;
                }
                Some((dy * 8. + dx, dx, dy, em, leaf, run))
            })
            .collect();
        runs.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let Some((selected, glyph)) = runs
            .iter()
            .enumerate()
            .find_map(|(i, (.., leaf, run))| Self::glyph_at(leaf, run, x, y).map(|g| (i, g)))
        else {
            return Click::default();
        };
        let (.., leaf, run) = runs[selected];
        let value = run.text.trim();
        let count = value.chars().count();
        let leading = run.text.chars().take_while(|c| c.is_whitespace()).count();
        let offset = glyph.saturating_sub(leading).min(count - 1);
        let mut neighbors = [None, None];
        // A long Japanese run can easily exceed 128 bytes. Keep a bounded
        // window centred on the clicked glyph, not an arbitrary byte prefix.
        let (clicked, offset) = if count <= 64 {
            (value, offset)
        } else {
            let start = offset.saturating_sub(24).min(count - 64);
            let mut chars = value.chars();
            chars.by_ref().take(start).for_each(drop);
            let tail = chars.as_str();
            chars.by_ref().take(64).for_each(drop);
            (&tail[..tail.len() - chars.as_str().len()], offset - start)
        };
        let mut words = Vec::with_capacity(runs.len().min(24));
        words.push(clicked.to_owned());
        let mut same_row = 1;
        for row in [true, false] {
            for (i, (.., adjacent, r)) in runs.iter().enumerate() {
                if i == selected {
                    continue;
                }
                if words.len() == 24 {
                    break;
                }
                if ((adjacent.at.y - leaf.at.y).abs() <= 0.25) != row {
                    continue;
                }
                let text = r.text.trim();
                if text.len() > 128 {
                    continue;
                }
                words.push(text.to_owned());
                if row {
                    same_row += 1;
                    let side = usize::from(adjacent.at.x > leaf.at.x);
                    if neighbors[side].is_none() && (adjacent.at.x - leaf.at.x).abs() > 0.25 {
                        neighbors[side] = Some(text.to_owned());
                    }
                }
            }
        }
        Click {
            words,
            offset,
            same_row,
            neighbors,
        }
    }

    // Match a literal value together with its adjacent column, never a
    // number by itself. Only inspect an already received visible page.
    #[cfg(test)]
    fn locate_cell(&self, hint: &CellHint) -> Option<Point> {
        Self::unique_cell([self], hint)
    }
    pub fn unique_cell<'a>(
        sheets: impl IntoIterator<Item = &'a Sheet>,
        hint: &CellHint,
    ) -> Option<Point> {
        let mut point = None;
        for sheet in sheets {
            sheet.match_cells(hint, &mut point)?;
        }
        point
    }
    fn match_cells(&self, hint: &CellHint, point: &mut Option<Point>) -> Option<()> {
        let mut examined = 0;
        for leaf in &self.leaves {
            let Some(run) = &leaf.text else { continue };
            if run.text != hint.text {
                continue;
            }
            examined += 1;
            if examined > 32 {
                return None;
            }
            let mut left = None;
            let mut right = None;
            for other in &self.leaves {
                if (other.at.y - leaf.at.y).abs() > 0.25 {
                    continue;
                }
                let Some(text) = &other.text else { continue };
                let dx = other.at.x - leaf.at.x;
                if dx == 0. || text.text.trim().is_empty() {
                    continue;
                }
                let neighbor = if dx < 0. { &mut left } else { &mut right };
                if neighbor.is_none_or(|(dist, _)| dx.abs() < dist) {
                    *neighbor = Some((dx.abs(), text.text.trim()));
                }
            }
            if (!hint.before.is_empty() && left.is_none_or(|(_, s)| s != hint.before))
                || (!hint.after.is_empty() && right.is_none_or(|(_, s)| s != hint.after))
            {
                continue;
            }
            if point.is_some() || run.glyphs.len() != run.text.chars().count() {
                return None;
            }
            let x = run.glyphs.get(hint.glyph).map_or(run.end, |g| g.x);
            *point = Some((self.index, leaf.at.x + x, leaf.at.y));
        }
        Some(())
    }

    #[cfg(test)]
    pub fn locate(&self, pos: Point, hint: &Hint, column: u32) -> Option<(Point, Anchor)> {
        self.resolve(pos, hint, column).ok().flatten()
    }

    // Verify the source prefix from the reported origin, across script
    // changes and wraps. Cache just this span's positions for local moves.
    fn project(
        &self,
        pos: Point,
        span: &SourceSpan,
        column: u32,
    ) -> Result<Option<(Point, Anchor)>, ()> {
        let mut found = None;
        for (index, leaf) in self.leaves.iter().enumerate() {
            if (leaf.at.y - pos.2).abs() > 0.02 || leaf.at.x > pos.1 + 0.02 {
                continue;
            }
            let Some(run) = &leaf.text else { continue };
            if leaf.at.x + run.end < pos.1 - 0.02 {
                continue;
            }
            let Some(start) = run.glyphs.iter().enumerate().position(|(i, g)| {
                (leaf.at.x + g.x - pos.1).abs() <= 0.02
                    || (i == 0 && (leaf.at.x - pos.1).abs() <= 0.02)
            }) else {
                continue;
            };
            if let Some(hit) = self.verify(index, start, span, column) {
                if found.is_some() {
                    return Err(());
                }
                found = Some(hit);
            }
        }
        Ok(found)
    }

    fn verify(
        &self,
        index: usize,
        start: usize,
        span: &SourceSpan,
        column: u32,
    ) -> Option<(Point, Anchor)> {
        let mut source = span.text.chars().peekable();
        let mut points = Vec::with_capacity(span.text.chars().count() + 1);
        let mut previous: Option<(f32, f32)> = None;
        for leaf in self.leaves[index..].iter().take(4 * Hint::WINDOW) {
            // Decoration and link geometry can be interleaved with text.
            // Ignore only objects behind the current advance, then require
            // the very next glyph to match both geometry and source.
            let Some(run) = leaf.text.as_ref() else {
                let (end, baseline) = previous?;
                if leaf.at.x < end && (leaf.at.y - baseline).abs() > 0.02 {
                    continue;
                }
                return None;
            };
            let (x, y) = (leaf.at.x, leaf.at.y);
            let skip = if let Some((end, baseline)) = previous {
                if (y - baseline).abs() <= 0.02 {
                    if (x - end).abs() > 0.02 {
                        return None;
                    }
                } else if y <= baseline || x >= end {
                    return None;
                }
                0
            } else {
                start
            };
            previous = Some((x + run.end, y));
            for (i, printed) in run.text.chars().enumerate().skip(skip) {
                let expected = source.next()?;
                if !span.matches(expected, printed) {
                    return None;
                }
                points.push((self.index, x + run.glyphs.get(i)?.x, y));
                if source.peek().is_none() {
                    points.push((
                        self.index,
                        x + run.glyphs.get(i + 1).map_or(run.end, |g| g.x),
                        y,
                    ));
                    let point = *points.get(span.offset)?;
                    let first = column.checked_sub(span.offset as u32)?;
                    return Some((
                        point,
                        Anchor::Span {
                            first,
                            text: span.text.clone(),
                            points,
                        },
                    ));
                }
            }
        }
        None
    }

    // Missing or ambiguous matches can guide scrolling, never a marker.
    pub fn resolve(
        &self,
        pos: Point,
        hint: &Hint,
        column: u32,
    ) -> Result<Option<(Point, Anchor)>, ()> {
        if self.index != pos.0 {
            return Err(());
        }
        if let Some(span) = &hint.span
            && let Some(hit) = self.project(pos, span, column)?
        {
            return Ok(Some(hit));
        }
        // The origin line can repeat verbatim further down a paragraph.
        // Without a known start, require unique context across wrapped lines.
        if (hint.span.is_some() || hint.left.len() < 16)
            && let Some(hit) = self.match_line(pos, hint, column, false)?
        {
            return Ok(Some(hit));
        }
        if column < 16 && !hint.has_context() {
            return Ok(None);
        }
        self.match_line(pos, hint, column, true)
    }

    fn match_line(
        &self,
        pos: Point,
        hint: &Hint,
        column: u32,
        wrapped: bool,
    ) -> Result<Option<(Point, Anchor)>, ()> {
        // Japanese text is frequently split at each change of script.
        // Only join consecutive text at the same baseline, with no gap.
        let mut found = None;
        // A math span may end just before the space introducing the next
        // text run. Never bridge a table column or a different baseline.
        let gap = if hint.left.iter().take(16).any(|c| c.is_whitespace()) {
            4.0
        } else {
            0.0
        };
        let mut it = self.leaves.iter().peekable();
        while let Some(leaf) = it.next() {
            let Some(first) = &leaf.text else { continue };
            if wrapped && leaf.at.y < pos.2 - 0.02 {
                continue;
            }
            if !wrapped && ((leaf.at.y - pos.2).abs() > 0.02 || leaf.at.x > pos.1 + gap + 0.02) {
                continue;
            }
            let mut run = first.clone();
            while let Some(next) = it.peek() {
                let Some(right) = next.text.as_ref() else {
                    break;
                };
                let shift = next.at.x - leaf.at.x;
                if (next.at.y - leaf.at.y).abs() > 0.02
                    || (shift - run.end).abs() > 0.02
                    || shift <= 0.
                    || run.glyphs.len() + right.glyphs.len() > 4096
                {
                    break;
                }
                let line = Arc::make_mut(&mut run);
                line.text.push_str(&right.text);
                line.glyphs.extend(right.glyphs.iter().map(|g| Glyph {
                    id: g.id,
                    x: g.x + shift,
                }));
                line.end = shift + right.end;
                it.next();
            }
            if !wrapped && pos.1 > leaf.at.x + run.end + 0.02 {
                continue;
            }
            let Some((glyph, x)) = run.offset(hint)? else {
                continue;
            };
            // A line ending alone cannot prove the next printed position.
            if glyph == run.glyphs.len() && hint.continues() {
                continue;
            }
            if !wrapped
                && leaf.at.x > pos.1 + 0.02
                && (hint.left.get(glyph).is_none_or(|c| !c.is_whitespace()) || run.glyphs.len() < 3)
            {
                continue;
            }
            if wrapped
                && (glyph.min(hint.left.len()) + (run.glyphs.len() - glyph).min(hint.right.len())
                    < 6
                    || ((leaf.at.y - pos.2).abs() <= 0.02
                        && (pos.1 - leaf.at.x).abs() > run.end + 0.02))
            {
                continue;
            }
            if found.is_some() {
                return Err(());
            }
            let origin = (self.index, leaf.at.x, leaf.at.y);
            found = Some((
                (self.index, origin.1 + x, origin.2),
                Anchor::Line(LineAnchor {
                    origin,
                    run,
                    column,
                    glyph,
                }),
            ));
        }
        Ok(found)
    }
}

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
mod tests {
    use super::*;

    #[test]
    fn reading_anchor_uses_unique_visible_text_only() {
        let make = |y| Sheet {
            epoch: Arc::new(()),
            index: 3,
            total: 5,
            size: (600., 800.),
            leaves: vec![Leaf {
                at: Entry {
                    x: 23.,
                    y,
                    id: [1; 16],
                },
                text: Some(Arc::new(test_line("月の満ち欠けを観測する"))),
            }],
        };
        let old = make(400.);
        let mut new = make(418.);
        assert_eq!(new.reading_shift(&old, 400., 100.), None);
        new.epoch = old.epoch.clone();
        assert_eq!(new.reading_shift(&old, 400., 100.), Some(18.));
        new.leaves.extend(make(430.).leaves);
        assert_eq!(new.reading_shift(&old, 400., 100.), None);
    }
    #[test]
    fn gaps_and_whitespace_are_not_glyphs() {
        let sheet = Sheet {
            epoch: Arc::new(()),
            index: 0,
            total: 1,
            size: (300., 400.),
            leaves: vec![Leaf {
                at: Entry {
                    x: 10.,
                    y: 40.,
                    id: [2; 16],
                },
                text: Some(Arc::new(test_line("星 空"))),
            }],
        };
        for (x, y) in [(9., 37.), (25., 37.), (40., 37.), (11., 44.)] {
            assert!(!sheet.text_at(x, y));
            assert!(sheet.nearby(x, y).words.is_empty());
        }
        assert!(sheet.text_at(30., 37.));
        assert_eq!(sheet.nearby(31., 37.).offset, 2);
    }

    #[test]
    fn cursor_uses_glyph_advances_and_requires_a_unique_match() {
        let hint = Hint::new("反応".chars().rev(), "速度".chars());
        let line = test_line("反応速度");
        assert_eq!(line.offset(&hint), Ok(Some((2, 20.))));
        assert_eq!(test_line("反応速度反応速度").offset(&hint), Err(()));
        assert_eq!(test_line("反応式").offset(&hint), Ok(None));
        let mut ligature = test_line("office");
        ligature.glyphs.pop();
        assert_eq!(
            ligature.offset(&Hint::new("off".chars().rev(), "ice".chars())),
            Ok(None)
        );
    }

    #[test]
    fn snapshots_reject_unknown_and_truncated_packets() {
        let mut store = Store::default();
        let frame = super::super::tests::cursor_frame(1);
        for n in 0..=frame.len() {
            store.apply(&frame[..n]);
            assert!(store.page(0).is_none());
        }
    }

    #[test]
    fn stale_pages_do_not_change_layout_or_starve_the_view() {
        assert!(skip_result(4, 5, 1, 1, true, false));
        assert!(!skip_result(4, 5, 1, 1, true, true));
        assert!(!skip_result(4, 5, 1, 1, false, false));
        assert!(skip_result(4, 5, 0, 1, true, true));
        assert!(skip_result(4, 5, 40, 41, true, true));
        assert!(!skip_result(5, 5, 40, 41, true, false));
    }

    #[test]
    fn only_trusted_glyphs_are_reused() {
        let mut run = test_line("aba");
        run.style = Some([1; 12]);
        let group = r##"<g transform="matrix(1 0 0 -1 38 44.58)"><use xlink:href="#gA" x="0" y="0" fill="#000000" fill-rule="nonzero"/><use xlink:href="#gB" x="10" y="0" fill="#000000" fill-rule="nonzero"/><use xlink:href="#gA" x="20" y="0" fill="#000000" fill-rule="nonzero"/></g>"##;
        let mut dictionary = HashMap::new();
        read_glyphs(group, &run, &mut dictionary).unwrap();
        assert_eq!(write_group(group, &run, &dictionary).unwrap(), group);
        let joined = joined_run("afia").unwrap();
        let mut joined_ids = Dictionary::from([(1, "gA"), (2, "gB")]);
        assert!(read_glyphs(group, &joined, &mut joined_ids).is_none());
        assert!(write_group(group, &joined, &joined_ids).is_none());
        assert!(write_group(group, &test_line("abc"), &dictionary).is_none());
        assert!(
            read_glyphs(
                &group.replace("x=\"10\"", "x=\"12\""),
                &run,
                &mut HashMap::new()
            )
            .is_none()
        );
        assert!(
            read_glyphs(
                &group.replace("#000000", "#123456"),
                &run,
                &mut HashMap::new()
            )
            .is_none()
        );
        assert!(
            read_glyphs(
                &group.replace("#gB", "#gA\" onload=\"evil"),
                &run,
                &mut HashMap::new()
            )
            .is_none()
        );
    }

    #[test]
    fn a_new_session_cannot_reuse_old_items() {
        let mut store = Store::default();
        let line = Arc::new(test_line("研究結果は星空写真"));
        let id = [7; 16];
        store.entries.insert(id, Node::Text(line));
        store.apply(&super::super::tests::cursor_frame(7));
        let page = store.page(0).unwrap();
        let hint = Hint::new("研究".chars().rev(), "結果は星空写真".chars());
        let (pos, anchor) = page.locate((0, 0., 0.), &hint, 2).unwrap();
        assert_eq!(pos, (0, 20., 0.));
        let next = Hint::new("研究結".chars().rev(), "果は星空写真".chars());
        assert_eq!(anchor.moved(&next, 3), Some((0, 30., 0.)));
        assert_eq!(anchor.moved(&next, 4), None);
        assert!(page.locate((1, 0., 0.), &hint, 2).is_none());
        assert!(page.locate((0, 0., 16.), &hint, 2).is_none());
        let mut frame = super::super::tests::cursor_frame(7);
        frame.splice(..8, b"new,".iter().copied());
        store.apply(&frame);
        assert!(store.page(0).is_none());
        assert!(!Arc::ptr_eq(&store.epoch, &page.epoch));
    }

    #[test]
    fn unrelated_files_back_off_only_while_lookups_go_unanswered() {
        let mut probes = Probes::default();
        let now = std::time::Instant::now();
        let later = |ms| now + std::time::Duration::from_millis(ms);
        probes.sent(now, false);
        assert!(!probes.wait(later(180)));
        probes.sent(later(190), true);
        assert!(probes.wait(later(200)));
        probes.reply();
        assert!(!probes.wait(later(240)));
        probes.sent(later(250), true);
        probes.sent(later(480), true);
        assert!(probes.wait(later(490)));
        assert!(!probes.wait(later(1700)));
        probes.sent(later(1800), false);
        assert!(!probes.wait(later(1820)));
    }
    #[test]
    fn markers_and_the_caret_after_a_heading_resolve_to_visible_glyphs() {
        let target = |s: &str, col: usize| {
            let chars: Vec<_> = s.chars().collect();
            Hint::clicked(
                col as u32,
                chars[..col].iter().rev().copied(),
                chars[col..].iter().copied(),
            )
        };
        for col in 0..=3 {
            assert_eq!(target("== 【評価】", col).0, 3);
        }
        assert_eq!(target("== 【評価】", 7).0, 6);
        assert_eq!(target("== 【評価】   ", 9).0, 6);
        assert_eq!(target("=== 😀β", 6).0, 5);
        assert_eq!(target("a == b", 6).0, 6);
        assert_eq!(target("== ", 2).0, 2);
        let s = "  \"値|−1.23|4.56\",";
        let (_, hint) = target(s, s.chars().count() - 1);
        let cell = hint.cell().unwrap();
        assert_eq!(
            (cell.text.as_str(), cell.before.as_str()),
            ("4.56", "−1.23")
        );
    }
    #[test]
    fn absolute_values_and_plain_text_keep_normal_cursor_sync() {
        assert!(
            Hint::new("$ a |x".chars().rev(), "| b $".chars())
                .cell()
                .is_none()
        );
        assert!(
            Hint::new("\"a\nA|".chars().rev(), "X|B\n\"".chars())
                .cell()
                .is_none()
        );
        let left = "\"one|two|three|four|光";
        let right = "量|five|six|seven|eight\"";
        assert_eq!(
            Hint::new(left.chars().rev(), right.chars())
                .cell()
                .unwrap()
                .text,
            "光量"
        );
    }

    #[test]
    fn table_glyphs_map_both_ways_and_repeated_rows_are_ambiguous() {
        let mut sheet = Sheet {
            epoch: Arc::new(()),
            index: 1,
            total: 2,
            size: (160., 100.),
            leaves: vec![],
        };
        for (y, label) in [(20., "実測"), (29., "予測")] {
            for (x, text) in [(10., label), (50., "0.428")] {
                sheet.leaves.push(Leaf {
                    at: Entry { x, y, id: [0; 16] },
                    text: Some(Arc::new(test_line(text))),
                });
            }
        }
        let hit = sheet.nearby(71., 23.);
        assert_eq!(hit.words[0], "0.428");
        assert_eq!(hit.offset, 2);
        assert!(sheet.nearby(110., 40.).words.is_empty());
        let h = Hint::new("\"予測|0.".chars().rev(), "428\"".chars());
        let cell = h.cell().unwrap();
        assert_eq!(sheet.locate_cell(&cell), Some((1, 70., 29.)));
        assert_eq!(Sheet::unique_cell([&sheet, &sheet], &cell), None);
        sheet.leaves[0].text = Some(Arc::new(test_line("予測")));
        assert_eq!(sheet.locate_cell(&cell), None);
        assert!(Hint::new("予測".chars(), "値".chars()).cell().is_none());
    }

    #[test]
    fn japanese_runs_share_a_baseline_but_columns_do_not() {
        let mut sheet = Sheet {
            epoch: Arc::new(()),
            index: 0,
            total: 1,
            size: (100., 120.),
            leaves: Vec::new(),
        };
        for (x, text) in [(10., "研究結果"), (50., "は"), (60., "星空写真")] {
            sheet.leaves.push(Leaf {
                at: Entry {
                    x,
                    y: 20.,
                    id: [1; 16],
                },
                text: Some(Arc::new(test_line(text))),
            });
        }
        let h = Hint::new("研究結果は星".chars().rev(), "空写真".chars());
        assert_eq!(sheet.locate((0, 10., 20.), &h, 6).unwrap().0, (0, 70., 20.));
        sheet.leaves[2].at.x += 8.;
        assert!(sheet.locate((0, 10., 20.), &h, 6).is_none());
    }
    #[test]
    fn unmatched_source_never_confirms_a_marker_at_the_reported_origin() {
        let sheet = Sheet {
            epoch: Arc::new(()),
            index: 0,
            total: 1,
            size: (200., 300.),
            leaves: vec![Leaf {
                at: Entry {
                    x: 10.,
                    y: 20.,
                    id: [0; 16],
                },
                text: Some(Arc::new(test_line("異なる文字列"))),
            }],
        };
        for s in [
            "長い文章が入る。",
            "短",
            "x",
            "#strong[赤]",
            "手順1.2を示す。",
        ] {
            let hint = Hint::new("".chars(), s.chars());
            assert!(sheet.locate((0, 10., 20.), &hint, 0).is_none());
        }
    }

    #[test]
    fn a_soft_wrap_belongs_to_the_next_printed_character() {
        let before = "今日の観測を終えた。";
        let after = "明日の記録を準備する。";
        let sheet = Sheet {
            epoch: Arc::new(()),
            index: 2,
            total: 4,
            size: (300., 400.),
            leaves: [
                (20., 20., before),
                (10., 34., "明"),
                (20., 34., "日の記録を準備する。"),
            ]
            .into_iter()
            .map(|(x, y, text)| Leaf {
                at: Entry { x, y, id: [1; 16] },
                text: Some(Arc::new(test_line(text))),
            })
            .collect(),
        };
        let origin = (2, 20., 20.);
        let column = before.chars().count() as u32;
        let hint = Hint::new(before.chars().rev(), after.chars());
        let target = (2, 10., 34.);
        assert_eq!(sheet.locate(origin, &hint, column).unwrap().0, target);
        let start = Hint::new("".chars(), before.chars().chain(after.chars()));
        let (_, span) = sheet.locate(origin, &start, 0).unwrap();
        assert_eq!(span.moved(&hint, column), Some(target));
        let (_, anchor) = sheet.match_line(origin, &start, 0, false).unwrap().unwrap();
        assert_eq!(anchor.moved(&hint, column), None);
        let end = Hint::new(before.chars().rev(), "\n".chars());
        assert_eq!(anchor.moved(&end, column), Some((2, 120., 20.)));
    }

    #[test]
    fn wrapped_japanese_caret_uses_unique_context_not_the_first_span() {
        let mut sheet = Sheet {
            epoch: Arc::new(()),
            index: 6,
            total: 8,
            size: (600., 800.),
            leaves: vec![],
        };
        for (y, s) in [
            (20., "進捗率 42.50 %"),
            (55., "夜間に観測した星を翌日の星図に記録しておきます。"),
        ] {
            sheet.leaves.push(Leaf {
                at: Entry {
                    x: 10.,
                    y,
                    id: [1; 16],
                },
                text: Some(Arc::new(test_line(s))),
            });
        }
        let left = "夜間に観測した星を翌日の星図に記録して";
        let h = Hint::new(left.chars().rev(), "おきます。".chars());
        let result = sheet.locate((6, 10., 20.), &h, 170).unwrap();
        assert_eq!(result.0, (6, 10. + left.chars().count() as f32 * 10., 55.));
        let copy = sheet.leaves[1].text.clone();
        sheet.leaves.push(Leaf {
            at: Entry {
                x: 10.,
                y: 85.,
                id: [1; 16],
            },
            text: copy,
        });
        assert!(sheet.locate((6, 10., 20.), &h, 170).is_none());
        assert!(sheet.resolve((6, 10., 20.), &h, 170).is_err());
    }
    #[test]
    fn invalid_references_and_cycles_do_not_expand() {
        let data = [0xff; 32];
        let body = Body(&data);
        assert!(body.back(0, 8, 32).is_none());
        assert!(body.array(0, 48, 32, MAX_NODES).is_none());
        let mut store = Store::default();
        let item = Entry {
            x: 0.,
            y: 0.,
            id: [9; 16],
        };
        store
            .entries
            .insert(item.id, Node::Group(vec![item.clone()]));
        store.apply(&super::super::tests::cursor_frame(9));
        assert!(store.page(0).is_none());
    }

    #[test]
    fn socket_updates_match_exported_pixels_and_reject_reflow() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let svg = |id| {
            STANDARD.encode(format!(r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100pt" height="120pt" viewBox="0 0 100 120"><g transform="matrix(1 0 0 -1 12 20)"><use xlink:href="#gA" x="0" y="0" fill="#000000" fill-rule="nonzero"/><use xlink:href="#gB" x="10" y="0" fill="#000000" fill-rule="nonzero"/><use xlink:href="#g{id}" x="20" y="0" fill="#000000" fill-rule="nonzero"/></g><defs><symbol id="gA" overflow="visible"><path d="M0 0h5v8h-5Z"/></symbol><symbol id="gB" overflow="visible"><path d="M0 0h8v6h-8Z"/></symbol></defs></svg>"##))
        };
        let epoch = Arc::new(());
        let sheet = |text, id, x| {
            let mut run = test_line(text);
            run.style = Some([1; 12]);
            Arc::new(Sheet {
                epoch: epoch.clone(),
                index: 0,
                total: 1,
                size: (100., 120.),
                leaves: vec![Leaf {
                    at: Entry {
                        id: [id; 16],
                        x,
                        y: 20.,
                    },
                    text: Some(Arc::new(run)),
                }],
            })
        };
        let mut base = super::super::rasterize(&svg('A'), 200, None).unwrap();
        let previous = base.scene.as_mut().unwrap();
        previous.sheet = Some(sheet("aba", 1, 12.));
        let mut result = sheet("abb", 2, 12.).patch(previous, 200).unwrap();
        let expected = super::super::rasterize(&svg('B'), 200, None).unwrap();
        assert!(result.scene.as_ref().unwrap().provisional);
        assert!(sheet("abb", 2, 13.).patch(previous, 200).is_none());
        assert!(sheet("abc", 3, 12.).patch(previous, 200).is_none());
        let previous = super::super::Strip {
            rows: 0..base.height as usize,
            image: base.bgra,
        };
        let rows = result
            .strips(&[previous], |s| Some(s.as_slice()), |_, _, data| Ok(data))
            .unwrap();
        assert!(rows.into_iter().flat_map(|r| r.image).eq(expected.bgra));
    }

    #[test]
    fn split_japanese_runs_can_reflow_with_known_ink() {
        let epoch = Arc::new(());
        let make = |runs: &[(&str, u8, f32, f32)]| {
            Arc::new(Sheet {
                epoch: epoch.clone(),
                index: 0,
                total: 1,
                size: (100., 120.),
                leaves: runs
                    .iter()
                    .map(|&(text, id, x, y)| {
                        let mut run = test_line(text);
                        run.style = Some([1; 12]);
                        Leaf {
                            at: Entry { id: [id; 16], x, y },
                            text: Some(Arc::new(run)),
                        }
                    })
                    .collect(),
            })
        };
        let old = make(&[("日本", 1, 12., 20.), ("語", 2, 32., 20.)]);
        let new = make(&[
            ("日本語", 3, 12., 20.),
            ("日", 4, 12., 34.),
            ("本", 5, 22., 34.),
        ]);
        let ids = Dictionary::from([
            ('日' as u32, "gA"),
            ('本' as u32, "gB"),
            ('語' as u32, "gC"),
        ]);
        let group = |leaf: &Leaf| {
            write_group(
                &format!("{TRANSFORM}{} {})\">", leaf.at.x, leaf.at.y),
                leaf.text.as_ref().unwrap(),
                &ids,
            )
            .unwrap()
        };
        let source = PageSource {
            header: String::new(),
            unit_viewbox: true,
            parts: old.leaves.iter().map(|l| group(l).into()).collect(),
            glyphs: Default::default(),
        };
        let changed = new
            .replace_line(&old, &source)
            .expect("reflow of verified text");
        let expected: Vec<Arc<str>> = new.leaves.iter().map(|l| group(l).into()).collect();
        assert_eq!(changed.parts, expected);
        assert!(
            make(&[("日本語", 3, 12., 20.), ("未知", 6, 12., 34.)])
                .replace_line(&old, &source)
                .is_none()
        );
        let mut broken = source.clone();
        broken.parts.insert(1, Arc::from("<path/>"));
        assert!(new.replace_line(&old, &broken).is_none());
    }

    fn word(b: &mut [u8], i: usize, n: i32) {
        b[i..i + 4].copy_from_slice(&n.to_le_bytes())
    }
    fn array(b: &mut [u8], i: usize, p: i32, n: i32) {
        word(b, i, p - i as i32);
        word(b, i + 4, n)
    }

    fn text_body() -> Vec<u8> {
        // A minimal group containing one translated LTR text item.
        let mut body = vec![0u8; 256];
        body[..11].copy_from_slice(b"ltr\0#000aba");
        for (i, id) in [1, 2, 1].into_iter().enumerate() {
            word(&mut body, 20 + i * 20, 10f32.to_bits() as i32);
            word(&mut body, 28 + i * 20, id);
        }
        array(&mut body, 76, 4, 4);
        array(&mut body, 92, 0, 3);
        array(&mut body, 100, 72, 1);
        word(&mut body, 108, 10f32.to_bits() as i32);
        array(&mut body, 112, 8, 3);
        array(&mut body, 120, 12, 3);
        word(&mut body, 128, 12f32.to_bits() as i32);
        word(&mut body, 132, 20f32.to_bits() as i32);
        body[136..168].fill(2);
        body[168] = 4;
        word(&mut body, 172, 84 - 172);
        word(&mut body, 176, 112 - 176);
        body[200..216].fill(7);
        body[216] = 6;
        array(&mut body, 220, 128, 1);
        let empty = super::super::tests::cursor_frame(7);
        body.extend_from_slice(&empty[40..]);
        let trailer = body.len() - 36;
        array(&mut body, trailer, 152, 2);
        body
    }

    // Three physical glyphs, with a potentially joined middle glyph.
    fn joined_run(text: &str) -> Option<Run> {
        let mut body = text.as_bytes().to_vec();
        let base = body.len();
        body.extend(text_body());
        array(&mut body, base + 112, 0, base as i32);
        word(&mut body, base + 40, 13.5f32.to_bits() as i32);
        Body(&body).text(base + 172, base + 152)
    }

    #[test]
    fn joined_letters_share_one_real_position_without_shifting_other_words() {
        for cluster in ["ff", "fi", "fl", "ffi", "ffl"] {
            let text = format!("a{cluster}a");
            let run = joined_run(&text).unwrap();
            assert_eq!(run.end, 33.5);
            assert!(!run.aligned);
            let sheet = Sheet {
                epoch: Arc::new(()),
                index: 0,
                total: 1,
                size: (100., 100.),
                leaves: vec![Leaf {
                    at: Entry {
                        x: 10.,
                        y: 20.,
                        id: [1; 16],
                    },
                    text: Some(Arc::new(run)),
                }],
            };
            let hint = |i| Hint::new(text[..i].chars().rev(), text[i..].chars());
            let origin = (0, 10., 20.);
            let (_, anchor) = sheet.locate(origin, &hint(0), 0).unwrap();
            let xs = std::iter::once(10.)
                .chain(std::iter::repeat_n(20., cluster.len()))
                .chain([33.5, 43.5]);
            for (i, x) in xs.enumerate() {
                let expected = (0, x, 20.);
                let hit = sheet.locate(origin, &hint(i), i as u32).unwrap();
                assert_eq!(hit.0, expected);
                assert_eq!(anchor.moved(&hint(i), i as u32), Some(expected));
            }
            assert_eq!(sheet.nearby(27., 17.).offset, 1);
            assert_eq!(sheet.nearby(35., 17.).offset, text.len() - 1);
        }
    }

    #[test]
    fn ambiguous_or_inconsistent_clusters_do_not_create_coordinates() {
        assert!(joined_run("aba").unwrap().aligned);
        assert!(joined_run("fif").unwrap().aligned);
        for text in [
            "abcd",
            "afib",
            "fifi",
            "afifa",
            "afffa",
            "a\u{301}ba",
            "a\u{200d}ba",
        ] {
            assert!(joined_run(text).is_none(), "{text:?}");
        }
    }

    // Put the translated group on page three, outside the initial window.
    fn middle_frame(body: &[u8]) -> Vec<u8> {
        let pages = body.len() - 132 - 24;
        let mut frame = b"new,".to_vec();
        frame.extend_from_slice(&body[..pages]);
        for index in 0..5 {
            frame.extend([if index == 2 { 7 } else { 2 }; 16]);
            frame.extend_from_slice(&body[pages + 16..pages + 24]);
        }
        let tail = frame.len();
        frame.extend_from_slice(&body[pages + 24..]);
        word(&mut frame, tail + 8, -128);
        word(&mut frame, tail + 12, 5);
        word(&mut frame, tail + 32, -160);
        for field in [tail + 60, tail + 96] {
            let offset = i32::from_le_bytes(Body(&frame).bytes(field).unwrap());
            word(&mut frame, field, offset - 4 * 24);
        }
        frame
    }

    #[test]
    fn figures_do_not_displace_middle_page_cursor_positions() {
        let mut store = Store::default();
        let frame = middle_frame(&text_body());
        store.apply(&frame);
        let bytes = store.bytes;

        // Opaque payload before the referenced arrays leaves their relative
        // offsets unchanged, as when an illustrated report embeds a bitmap.
        let mut illustrated = b"new,".to_vec();
        illustrated.resize(4 + MAX_BYTES + 8, 0);
        illustrated.extend_from_slice(&frame[4..]);
        store.apply(&illustrated);
        let middle = store.page(2).expect("middle page lost its text index");
        let hint = Hint::new("ab".chars().rev(), "a".chars());
        assert_eq!(
            middle.locate((2, 12., 20.), &hint, 2).unwrap().0,
            (2, 32., 20.)
        );
        assert_eq!(store.bytes, bytes);
    }

    #[test]
    fn wire_text_survives_an_empty_delta_and_invalid_offsets_fall_back() {
        let body = text_body();
        let empty = super::super::tests::cursor_frame(7);
        let trailer = body.len() - 36;
        let frame = [b"new,".as_slice(), &body].concat();
        let mut fractional = body.clone();
        for (i, advance) in [7.0703125f32, 2.680664, 5.678711].into_iter().enumerate() {
            word(&mut fractional, 20 + i * 20, advance.to_bits() as i32);
        }
        let row = Body(&fractional).text(172, 152).unwrap();
        assert!(row.aligned);
        assert_eq!(row.glyphs[2].x, 9.750977);
        word(&mut fractional, 40, 2.68123f32.to_bits() as i32);
        assert!(!Body(&fractional).text(172, 152).unwrap().aligned);
        // A space discarded by line wrapping has zero advance. Preserve the
        // rest of the run without accepting zero-width ink or internal gaps.
        let mut wrapped = body.clone();
        word(&mut wrapped, 60, 0);
        assert!(Body(&wrapped).text(172, 152).is_none());
        wrapped[10] = b' ';
        let row = Body(&wrapped).text(172, 152).unwrap();
        assert_eq!(row.end, 20.);
        word(&mut wrapped, 40, 0);
        wrapped[9] = b' ';
        assert!(Body(&wrapped).text(172, 152).is_none());
        let mut store = Store::default();
        store.apply(&frame);
        let before = store.page(0).unwrap();
        store.apply(&empty);
        assert!(
            Arc::ptr_eq(&before, &store.page(0).unwrap()),
            "cursor lookup must not flatten the page again"
        );
        let hint = Hint::new("ab".chars().rev(), "a".chars());
        let page = store.page(0).unwrap();
        assert_eq!(
            page.locate((0, 12., 20.), &hint, 2).unwrap().0,
            (0, 32., 20.)
        );
        for field in [220, 224, trailer, trailer + 4] {
            let mut invalid = frame.clone();
            word(&mut invalid, field + 4, i32::MAX);
            store.apply(&invalid);
            assert!(store.page(0).is_none());
            store.apply(&frame);
            assert!(store.page(0).is_some());
        }
    }

    fn oversized_body() -> Vec<u8> {
        let mut large = text_body();
        let entries = large.split_off(152);
        let extra = 81;
        let refs = 2048;
        large.resize(152 + refs * 24, 0);
        let start = large.len();
        large.extend_from_slice(&entries[..96]);
        word(&mut large, start + 20, 84 - (start + 20) as i32);
        word(&mut large, start + 24, 112 - (start + 24) as i32);
        array(&mut large, start + 68, 128, 1);
        for id in 0..extra {
            let p = large.len();
            large.resize(p + 48, 0);
            large[p..p + 16].fill(10 + id);
            large[p + 16] = 6;
            array(&mut large, p + 20, 152, refs as i32);
        }
        large.extend_from_slice(&entries[96..]);
        let t = large.len() - 36;
        array(&mut large, t, start as i32, 2 + extra as i32);
        large
    }

    #[test]
    fn more_wire_records_than_cached_nodes_still_allow_a_focused_page() {
        let mut body = text_body();
        let tail = body.split_off(152 + 2 * 48);
        for i in 0..MAX_NODES {
            let start = body.len();
            body.resize(start + 48, 0);
            word(&mut body, start, i as i32);
        }
        body.extend(tail);
        let vectors = body.len() - 36;
        array(&mut body, vectors, 152, (MAX_NODES + 2) as i32);
        let mut store = Store {
            focus: 2,
            ..Store::default()
        };
        store.apply(&middle_frame(&body));
        assert!(store.page(2).is_some());
        assert_eq!(store.entries.len(), 2);

        word(&mut body, 152 + 2 * 48, 1); // duplicate ID
        store.apply(&middle_frame(&body));
        assert!(store.page(2).is_none());
        word(&mut body, vectors + 4, (MAX_WIRE_NODES + 1) as i32);
        store.apply(&middle_frame(&body));
        assert!(store.page(2).is_none());
    }

    #[test]
    fn sparse_jump_waits_for_the_latest_point_on_the_same_layout() {
        let mut store = Store::default();
        let large = oversized_body();
        store.apply(&[b"new,".as_slice(), &large].concat());
        assert!(
            store.page(0).is_some(),
            "off-screen vectors exhausted the budget"
        );
        assert!(store.bytes <= MAX_BYTES);

        let frame = middle_frame(&large);
        store.apply(&frame);
        assert!(store.sparse && store.page(2).is_none());
        let now = std::time::Instant::now();
        let first = (2, 12., 20.);
        let latest = (2, 22., 20.);
        assert!(matches!(store.jump(Some(first), now), Jump::Request));
        assert!(matches!(store.jump(Some(latest), now), Jump::Pending));
        let empty = middle_frame(&super::super::tests::cursor_frame(7)[8..]);
        assert!(store.apply(&[b"diff-v1,".as_slice(), &empty[4..]].concat()));
        assert_eq!(store.resume_jump(&frame), Some(latest));
        store.apply(&frame);
        assert!(matches!(
            store.jump(Some(latest), now),
            Jump::Ready(Some(_))
        ));
        assert!(store.bytes <= MAX_BYTES);

        store.focus = 0;
        store.apply(&frame);
        assert!(matches!(store.jump(Some(first), now), Jump::Request));
        assert!(matches!(
            store.jump(Some((0, 0., 0.)), now),
            Jump::Ready(Some(_))
        ));
        assert_eq!(store.resume_jump(&frame), None);
        store.jump(Some(first), now);
        let mut edited = frame.clone();
        let page = edited.len() - 132 - 3 * 24;
        edited[page] ^= 1;
        assert_eq!(store.resume_jump(&edited), None);
        store.apply(&[b"diff-v1,".as_slice(), &edited[4..]].concat());
        assert_eq!(store.resume_jump(&frame), None);
    }

    #[test]
    fn repeated_ids_cannot_expand_an_unbounded_page() {
        let mut store = Store::default();
        let text = Entry {
            x: 0.,
            y: 0.,
            id: [1; 16],
        };
        store
            .entries
            .insert(text.id, Node::Text(Arc::new(test_line(&"x".repeat(4096)))));
        store.entries.insert([2; 16], Node::Group(vec![text; 100]));
        store.apply(&super::super::tests::cursor_frame(2));
        assert!(store.page(0).is_none());
    }

    #[test]
    fn offscreen_cell_jump_preserves_the_visible_page_and_rejects_duplicates() {
        let mut store = Store::default();
        store.entries.insert([0; 16], Node::Other);
        for (id, text) in [(1, "sample"), (2, "4.56")] {
            store
                .entries
                .insert([id; 16], Node::Text(Arc::new(test_line(text))));
        }
        store.entries.insert(
            [3; 16],
            Node::Group(vec![
                Entry {
                    x: 10.,
                    y: 50.,
                    id: [1; 16],
                },
                Entry {
                    x: 95.,
                    y: 50.,
                    id: [2; 16],
                },
            ]),
        );
        for page in 0..6 {
            let records = &mut store.history.pages;
            records.extend_from_slice(&[if page == 5 { 3 } else { 0 }; 16]);
            records.extend_from_slice(&400f32.to_le_bytes());
            records.extend_from_slice(&300f32.to_le_bytes());
        }
        let current = store.page(0).unwrap();
        let quoted = "\"sample|4.56\"";
        let (_, hint) = Hint::clicked(quoted.len() as u32, quoted.chars().rev(), [].into_iter());
        let cell = hint.cell().unwrap();
        assert_eq!(store.find_cell(&cell).unwrap().0, 5);
        assert!(Arc::ptr_eq(&current, &store.page(0).unwrap()));
        store.history.pages[24..40].fill(3);
        assert_eq!(store.find_cell(&cell), None);
        assert!(Arc::ptr_eq(&current, &store.page(0).unwrap()));
    }

    #[test]
    fn table_cells_require_complete_matching_columns() {
        let mut sheet = Sheet {
            epoch: Arc::new(()),
            index: 0,
            total: 1,
            size: (400., 300.),
            leaves: vec![],
        };
        for (x, text) in [(10., "第十一班"), (110., "1.50"), (200., "北側")] {
            sheet.leaves.push(Leaf {
                at: Entry {
                    x,
                    y: 32.,
                    id: [0; 16],
                },
                text: Some(Arc::new(test_line(text))),
            });
        }
        let at = |a: &str, b: &str| {
            let hint = Hint::new(a.chars().rev(), b.chars());
            hint.cell().and_then(|h| sheet.locate_cell(&h))
        };
        assert_eq!(at("\"一班|1.", "50|北\""), None);
        assert_eq!(at("\"第十一班|1.", "50|南側\""), None);
        assert_eq!(at("\"第十一班 | 1.", "50 | 北側\""), Some((0, 130., 32.)));
    }

    #[test]
    fn long_mixed_text_keeps_click_context_and_glyph_offset() {
        let text = "夜空に輝く星の観測記録。".repeat(10);
        let run = test_line(&text);
        let sheet = Sheet {
            epoch: Arc::new(()),
            index: 0,
            total: 1,
            size: (1500., 600.),
            leaves: vec![Leaf {
                at: Entry {
                    x: 10.,
                    y: 40.,
                    id: [0; 16],
                },
                text: Some(Arc::new(run)),
            }],
        };
        let hit = sheet.nearby(712., 37.);
        let word = hit.words.first().expect("long run");
        assert!(word.chars().count() <= 64);
        assert_eq!(word.chars().nth(hit.offset), text.chars().nth(70));
    }

    #[test]
    fn repeated_plain_lines_use_the_source_offset_or_decline_ambiguous_matches() {
        let line = "カメラの露出を少しずつ変えて写真に残す。";
        let width = line.chars().count();
        let mut sheet = Sheet {
            epoch: Arc::new(()),
            index: 0,
            total: 1,
            size: (300., 400.),
            leaves: Vec::new(),
        };
        let origin = (0, 10., 20.);
        for row in 0..8 {
            let y = 20. + row as f32 * 14.;
            sheet.leaves.push(Leaf {
                at: Entry {
                    x: 10.,
                    y,
                    id: [0; 16],
                },
                text: Some(Arc::new(test_line(line))),
            });
            let src = line.repeat(row + 1);
            let col = row * width + 5;
            let (l, r) = src.split_at(src.char_indices().nth(col).unwrap().0);
            let hint = Hint::new(l.chars().rev(), r.chars());
            let point = sheet.locate(origin, &hint, col as u32).map(|h| h.0);
            if col < Hint::WINDOW {
                assert_eq!(point, Some((0, 60., y)), "row {row}");
            } else {
                assert!(point.is_none() || point == Some((0, 60., y)), "row {row}");
            }
        }
    }

    #[test]
    fn decoration_and_wrap_preserve_source_positions() {
        let mut sheet = Sheet {
            epoch: Arc::new(()),
            index: 0,
            total: 1,
            size: (200., 300.),
            leaves: vec![],
        };
        for (x, y, text) in [
            (40., 10., Some("空")),
            (40., 11., None),
            (50., 10., Some("の色")),
            (20., 3., None),
            (10., 24., Some("です")),
        ] {
            sheet.leaves.push(Leaf {
                at: Entry { x, y, id: [0; 16] },
                text: text.map(|s| Arc::new(test_line(s))),
            });
        }
        let s = "#underline[空の色です]";
        let start = "#underline[".len();
        let hint = |i| {
            let (l, r) = s.split_at(s.char_indices().nth(start + i).unwrap().0);
            Hint::new(l.chars().rev(), r.chars())
        };
        let at = |i| sheet.locate((0, 40., 10.), &hint(i), (start + i) as u32);
        let (_, anchor) = at(0).unwrap();
        for (i, (x, y)) in [(40., 10.), (50., 10.), (60., 10.), (10., 24.), (20., 24.)]
            .into_iter()
            .enumerate()
        {
            assert_eq!(at(i).unwrap().0, (0, x, y));
            assert_eq!(anchor.moved(&hint(i), (start + i) as u32), Some((0, x, y)));
        }
        sheet.leaves[2].at.x += 20.;
        assert!(
            sheet
                .locate((0, 40., 10.), &hint(1), (start + 1) as u32)
                .is_none()
        );
    }

    #[test]
    fn markup_does_not_move_the_cursor_to_the_span_origin() {
        let prefix = "観測中に見つけた星を記録。";
        let suffix = "について調べる。";
        for (open, word, close) in [
            ("#strong[", "冬の星空", "]"),
            ("#text(fill: red)[", "光", "]"),
            ("#box[#emph[", "遠い星", "]]"),
            ("#emph[", "🌙が昇る", "]"),
            ("#link(\"https://example.com\")[", "地図", "]"),
            ("*", "説明文", "*"),
            ("#underline[", "観測中に見つけた星を記録。", "]"),
        ] {
            let src = format!("{prefix}{open}{word}{close}{suffix}");
            let mut sheet = Sheet {
                epoch: Arc::new(()),
                index: 0,
                total: 1,
                size: (500., 300.),
                leaves: vec![],
            };
            let mut x = 10.;
            let mut from = 0;
            let mut cases = Vec::new();
            for (s, gap) in [(prefix, open), (word, close), (suffix, "")] {
                let run = test_line(s);
                cases.push((from, x, s));
                from += s.len() + gap.len();
                let end = x + run.end;
                sheet.leaves.push(Leaf {
                    at: Entry {
                        x,
                        y: 20.,
                        id: [0; 16],
                    },
                    text: Some(Arc::new(run)),
                });
                x = end;
            }
            for (from, x, s) in cases {
                for (i, (at, _)) in s.char_indices().enumerate() {
                    let (l, r) = src.split_at(from + at);
                    let h = Hint::new(l.chars().rev(), r.chars());
                    let hit = sheet.locate((0, x, 20.), &h, l.chars().count() as u32);
                    assert_eq!(
                        hit.map(|h| h.0),
                        Some((0, x + i as f32 * 10., 20.)),
                        "{l}|{r}"
                    );
                }
            }
        }
    }

    #[test]
    fn inline_math_cannot_displace_adjacent_prose() {
        // Tinymist reports one span origin. A formula can touch the last
        // glyph of a sentence and share its baseline, even across fonts.
        let before = "観測図1.2の星の明るさを記録する。";
        let after = "次に望遠鏡を調整した。";
        let formula = "$k=2$";
        let source = format!("{before}{formula}{after}");
        let start = 15.;
        let n = before.chars().count();
        let mut sheet = Sheet {
            epoch: Arc::new(()),
            index: 2,
            total: 3,
            size: (500., 300.),
            leaves: Vec::new(),
        };
        for (x, y, text) in [
            (start, 30., before),
            (start + n as f32 * 10., 30., "𝑘"),
            (start, 44., "2"),
            (start + 10., 44., after),
        ] {
            sheet.leaves.push(Leaf {
                at: Entry { x, y, id: [1; 16] },
                text: Some(Arc::new(test_line(text))),
            });
        }
        for (first, len, origin) in [
            (0, n, (2, start, 30.)),
            (
                n + formula.len(),
                after.chars().count(),
                (2, start + 10., 44.),
            ),
        ] {
            let mut cached: Option<Anchor> = None;
            for i in 0..len {
                let col = first + i;
                let byte = source.char_indices().nth(col).unwrap().0;
                let hint = Hint::new(source[..byte].chars().rev(), source[byte..].chars());
                let expected = (2, origin.1 + i as f32 * 10., origin.2);
                let hit = sheet.locate(origin, &hint, col as u32);
                assert_eq!(hit.as_ref().map(|v| v.0), Some(expected), "column {col}");
                if let Some(anchor) = &cached {
                    assert_eq!(anchor.moved(&hint, col as u32), Some(expected));
                }
                cached = hit.map(|v| v.1);
            }
        }
    }

    #[test]
    fn cursor_after_math_uses_glyph_positions_past_the_leading_space() {
        let mut page = Sheet {
            epoch: Arc::new(()),
            index: 39,
            total: 40,
            size: (600., 800.),
            leaves: vec![Leaf {
                at: Entry {
                    x: 103.,
                    y: 80.,
                    id: [0; 16],
                },
                text: Some(Arc::new(test_line("North"))),
            }],
        };
        let prefix = "星空🌠の観測 $x^2 + y^2$ ";
        for i in 0..=5 {
            let s = format!("{prefix}{}", &"North"[..i]);
            let hint = Hint::new(s.chars().rev(), "North"[i..].chars());
            let (p, _) = page
                .locate((39, 100., 80.), &hint, s.chars().count() as u32)
                .unwrap();
            assert_eq!(p, (39, 103. + i as f32 * 10., 80.));
        }
        page.leaves[0].at.x = 115.;
        let h = Hint::new(prefix.chars().rev(), "North".chars());
        assert!(page.locate((39, 100., 80.), &h, 19).is_none());
    }

    fn test_line(text: &str) -> Run {
        Run {
            text: text.into(),
            style: None,
            aligned: true,
            joined: false,
            end: text.chars().count() as f32 * 10.,
            glyphs: text
                .chars()
                .enumerate()
                .map(|(i, c)| Glyph {
                    id: c as u32,
                    x: i as f32 * 10.,
                })
                .collect(),
        }
    }
}
