// SPDX-License-Identifier: GPL-3.0-or-later
//! Shared rectangular CSV/TSV reader for editing and inspection.
pub fn delimited(
    raw: &str,
    separator: char,
    mut emit: impl FnMut(usize, usize, String),
) -> Option<(usize, usize)> {
    if raw.len() > 1024 * 1024 {
        return None;
    }
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let raw = normalized.strip_suffix('\n').unwrap_or(&normalized);
    let mut chars = raw.chars().peekable();
    let (mut rows, mut cols, mut width) = (0, 0, 0);
    loop {
        let quoted = chars.peek() == Some(&'"');
        if quoted {
            chars.next();
            chars.peek()?;
        }
        let mut cell = String::new();
        while let Some(&c) = chars.peek() {
            if !quoted && (c == separator || c == '\n') {
                break;
            }
            chars.next();
            if quoted && c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                } else if chars.peek().is_none_or(|c| *c == separator || *c == '\n') {
                    break;
                } else {
                    return None;
                }
            }
            if c.is_control() && !matches!(c, '\t' | '\n') {
                return None;
            }
            cell.push(c);
            if quoted && chars.peek().is_none() {
                return None;
            }
        }
        if cols >= 100 || rows >= 5000 || (rows + 1) * (cols + 1) > 50000 {
            return None;
        }
        emit(rows, cols, cell);
        cols += 1;
        match chars.next() {
            Some(c) if c == separator => continue,
            sep => {
                rows += 1;
                if width == 0 {
                    width = cols;
                }
                if cols != width || rows > 5000 || rows * width > 50000 {
                    return None;
                }
                cols = 0;
                if sep.is_none() {
                    break;
                }
            }
        }
    }
    Some((rows, width))
}
