// SPDX-License-Identifier: GPL-3.0-or-later
//! Match page glyphs and table cells to source hints and preserve reading position.
use super::*;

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
    /// Approximate existing ink for a drag warning. Captions and table cells
    /// in the original frame move with it. No glyph allocation or export.
    pub fn overlaps_text(&self, original: [f32; 4], target: [f32; 4]) -> bool {
        let [x, y, w, h] = target;
        let [ox, oy, ow, oh] = original;
        self.leaves.iter().any(|leaf| {
            let Some(run) = &leaf.text else { return false };
            let left = leaf.at.x;
            let right = left + run.end;
            let center = leaf.at.y - Self::em(run) * 0.35;
            left < x + w
                && right > x
                && (y..y + h).contains(&center)
                && !(left >= ox - 1.
                    && right <= ox + ow + 1.
                    && (oy - 1. ..=oy + oh + 1.).contains(&center))
                && !run.text.trim().is_empty()
        })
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
    pub(super) fn locate_cell(&self, hint: &CellHint) -> Option<Point> {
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
    pub(super) fn match_cells(&self, hint: &CellHint, point: &mut Option<Point>) -> Option<()> {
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

    pub(super) fn joined_line<'a>(
        leaf: &Leaf,
        it: &mut std::iter::Peekable<impl Iterator<Item = &'a Leaf>>,
    ) -> Option<Arc<Run>> {
        let mut run = leaf.text.clone()?;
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
        Some(run)
    }

    pub(super) fn match_line(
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
            if leaf.text.is_none() {
                continue;
            }
            if wrapped && leaf.at.y < pos.2 - 0.02 {
                continue;
            }
            if !wrapped && ((leaf.at.y - pos.2).abs() > 0.02 || leaf.at.x > pos.1 + gap + 0.02) {
                continue;
            }
            let run = Self::joined_line(leaf, &mut it).ok_or(())?;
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
