// SPDX-License-Identifier: GPL-3.0-or-later
//! Tinymist has no source jump for strings passed to a cover template.
use super::*;
use typst_syntax::{LinkedNode, SyntaxKind as K};

pub struct CoverHint {
    value: String,
    glyph: usize,
    // Other values of the same tuple can distinguish two date rows.
    before: Vec<String>,
    after: Vec<String>,
}

impl CoverHint {
    pub fn new<I: Iterator<Item = char>>(
        offset: usize,
        line_start: usize,
        chars_at: impl Fn(usize) -> I,
    ) -> Option<Self> {
        // Only inspect the beginning of the main file, after debouncing.
        // Regular prose needs neither an allocation nor an extra parse.
        if offset > 8192
            || !chars_at(line_start)
                .take(512)
                .take_while(|c| !matches!(c, '\n' | '\r'))
                .any(|c| matches!(c, '"' | '(' | ')'))
        {
            return None;
        }
        let mut chars = chars_at(0);
        let mut src = String::with_capacity(offset + 512);
        while src.len() < offset {
            src.push(chars.next()?);
        }
        if src.len() != offset || src.contains("#pagebreak(") {
            return None;
        }
        src.extend(chars.take(2048));
        let tree = typst_syntax::parse(&src);
        let root = LinkedNode::new(&tree);
        let mut node = root.children().find(|n| {
            matches!(n.kind(), K::FuncCall | K::SetRule | K::LetBinding)
                && (n.range().start.saturating_sub(1)..=n.range().end).contains(&offset)
        })?;
        let mut template = false;
        let mut printable = node.kind() == K::SetRule
            || (node.kind() == K::LetBinding
                && matches!(
                    src[node.range()].split_whitespace().nth(1),
                    Some("title" | "author")
                ));
        let mut tuple = None;
        loop {
            match node.kind() {
                K::SetRule if !src[node.range()].starts_with("set document(") => return None,
                K::FuncCall => {
                    let callee = node.children().next()?;
                    let name = &src[callee.range()];
                    template = matches!(name, "cover" | "titlepage" | "title-page");
                    printable = template || name == "text";
                }
                K::Array => tuple = Some(node.clone()),
                K::Str if printable => break,
                K::Str => return None,
                K::Named
                    if !template
                        && !matches!(
                            src[node.range()].split_once(':')?.0.trim(),
                            "title" | "author" | "body"
                        ) =>
                {
                    return None;
                }
                K::LineComment | K::BlockComment | K::Raw | K::CodeBlock | K::Closure => {
                    return None;
                }
                _ => {}
            }
            let child = node.children().find(|n| {
                n.range().contains(&offset) || (n.kind() == K::Str && n.range().end == offset)
            });
            if template
                && child.as_ref().is_none_or(|n| {
                    matches!(
                        n.kind(),
                        K::Ident | K::Space | K::Comma | K::Colon | K::LeftParen | K::RightParen
                    )
                })
            {
                // The function name and the field keys are not printed.
                // For those carets go to the closest literal in the enclosing field or call.
                let mut stack = vec![node.clone()];
                let mut nearest = None;
                while let Some(n) = stack.pop() {
                    match n.kind() {
                        K::Str => {
                            let r = n.range();
                            let distance = offset.abs_diff(offset.clamp(r.start, r.end));
                            if nearest.as_ref().is_none_or(|(best, _)| distance < *best) {
                                nearest = Some((distance, n));
                            }
                        }
                        K::FuncCall | K::Args | K::Array | K::Dict | K::Named => {
                            stack.extend(n.children())
                        }
                        _ => {}
                    }
                }
                node = nearest?.1;
                tuple = node.parent().filter(|p| p.kind() == K::Array).cloned();
                break;
            }
            node = child?;
        }
        let literal = |n: &LinkedNode<'_>| {
            let text = src[n.range()].strip_prefix('"')?.strip_suffix('"')?;
            (!text.is_empty() && text.len() <= 1024 && !text.contains(['\\', '|', '\n', '\r']))
                .then(|| text.to_owned())
        };
        let value = literal(&node)?;
        let start = node.range().start + 1;
        let glyph = src[start..offset.clamp(start, start + value.len())]
            .chars()
            .count();
        let mut before = Vec::new();
        let mut after = Vec::new();
        if let Some(tuple) = tuple {
            for n in tuple.children().filter(|n| n.kind() == K::Str) {
                if n.range().start < node.range().start {
                    before.push(literal(&n)?);
                } else if n.range().start > node.range().start {
                    after.push(literal(&n)?);
                }
            }
        }
        if !template && value.chars().count() < 3 {
            return None;
        }
        Some(Self {
            value,
            glyph,
            before,
            after,
        })
    }
}

impl Store {
    pub fn find_cover(&mut self, hint: &CoverHint) -> Option<Point> {
        // Keep the active body snapshot. Only inspect the first page.
        if let Some(first) = &self.snapshot
            && first.index == 0
        {
            return first.cover_position(hint);
        }
        let active = self.snapshot.take();
        let first = self.page(0);
        self.snapshot = active;
        first?.cover_position(hint)
    }
}

impl Sheet {
    fn cover_position(&self, hint: &CoverHint) -> Option<Point> {
        let mut found = None;
        let mut it = self.leaves.iter().peekable();
        let mut candidates = 0;
        while let Some(leaf) = it.next() {
            let Some(run) = Self::joined_line(leaf, &mut it) else {
                continue;
            };
            let Some(start) = run.text.find(&hint.value) else {
                continue;
            };
            // A one-digit group or a month must not match part of an ID.
            if run.text != hint.value && hint.value.chars().count() < 3 {
                continue;
            }
            if !hint.before.is_empty() || !hint.after.is_empty() {
                candidates += 1;
                if candidates > 32 {
                    return None;
                }
                let mut before = hint.before.iter().peekable();
                let mut after = hint.after.iter().peekable();
                for other in &self.leaves {
                    if (other.at.y - leaf.at.y).abs() > 0.02 {
                        continue;
                    }
                    let Some(text) = &other.text else { continue };
                    let side = if other.at.x < leaf.at.x {
                        &mut before
                    } else if other.at.x >= leaf.at.x + run.end - 0.02 {
                        &mut after
                    } else {
                        continue;
                    };
                    if side.peek().is_some_and(|s| **s == text.text) {
                        side.next();
                    }
                }
                if before.peek().is_some() || after.peek().is_some() {
                    continue;
                }
            }
            let next = start + hint.value.chars().next()?.len_utf8();
            if found.is_some() || run.text[next..].contains(&hint.value) {
                return None;
            }
            let glyph = run.text[..start].chars().count() + hint.glyph;
            let x = run.glyphs.get(glyph).map_or(run.end, |g| g.x);
            found = Some((self.index, leaf.at.x + x, leaf.at.y));
        }
        found
    }
}
