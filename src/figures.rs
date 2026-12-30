// SPDX-License-Identifier: GPL-3.0-or-later
//! Explicit layout sessions and spreadsheet paste. No listeners on document changes.
use typst_syntax::{LinkedNode, SyntaxKind as K};

// Only capture calls in markup. Do not edit shared template definitions.
pub fn ranges(src: &str, selection: std::ops::Range<usize>) -> Vec<[usize; 2]> {
    let tree = typst_syntax::parse(src);
    let mut out = Vec::new();
    let mut last = 0;
    let mut stack = vec![LinkedNode::new(&tree)];
    while let Some(node) = stack.pop() {
        if matches!(node.kind(), K::Markup | K::ContentBlock | K::Args) {
            stack.extend(
                node.children()
                    .rev()
                    .filter(|n| node.kind() != K::Args || n.kind() == K::ContentBlock),
            );
            continue;
        }
        if node.kind() != K::FuncCall || node.offset() == 0 {
            continue;
        }
        let start = node.offset() - 1;
        if src.as_bytes()[start] != b'#' {
            continue;
        }
        let Some(name) = node.children().next() else {
            continue;
        };
        let call = &src[node.range()];
        let selected = selection.start == start && selection.end == node.range().end;
        if !matches!(
            &src[name.range()],
            "figure"
                | "image"
                | "table"
                | "grid"
                | "rect"
                | "smiles"
                | "reaction"
                | "molecule-grid"
                | "plot"
                | "lq.diagram"
                | "diagram"
        ) && !((call.starts_with("move(dx: ") || call.starts_with("place(dx: "))
            && call
                .lines()
                .next()
                .is_some_and(|l| l.ends_with("// vez-layout")))
            && !selected
        {
            if matches!(
                &src[name.range()],
                "align" | "block" | "box" | "columns" | "stack" | "pad" | "place" | "move"
            ) {
                stack.extend(
                    node.children()
                        .rev()
                        .filter(|n| matches!(n.kind(), K::ContentBlock | K::Args)),
                );
            }
            continue;
        }
        let mut end = node.range().end;
        let mut next = node.next_sibling();
        if next.as_ref().is_some_and(|x| x.kind() == K::Space) {
            next = next.and_then(|x| x.next_sibling());
        }
        if let Some(label) = next.filter(|x| x.kind() == K::Label) {
            end = label.range().end;
        }
        // Keep a grid's checksum and its matching end sentinel inside the transform.
        let mut from = start;
        if src[end..].starts_with("\n// end-vez-table") && src[..start].ends_with('\n') {
            let line = src[..start - 1].rsplit('\n').next().unwrap_or("");
            if line.starts_with("// vez-table ") {
                from = start - 1 - line.len();
                end += "\n// end-vez-table".len();
            }
        }
        if from < last {
            continue;
        }
        out.push([from, end]);
        last = end;
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub x: f32,
    pub y: f32,
    pub percent: f32,
    pub overlay: bool,
}
impl Default for Transform {
    fn default() -> Self {
        Self {
            x: 0.,
            y: 0.,
            percent: 100.,
            overlay: false,
        }
    }
}
// Page coordinates in points. A shared projection keeps the warning and outline aligned.
pub fn overlaps([x, y, w, h]: [f32; 4], [a, b, c, d]: [f32; 4]) -> bool {
    x < a + c && a < x + w && y < b + d && b < y + h
}

impl Transform {
    pub fn project(self, original: Self, [x, y, w, h]: [f32; 4]) -> [f32; 4] {
        let scale = self.percent / original.percent;
        let pt = 72. / 25.4;
        [
            x + (self.x - original.x) * pt,
            y + (self.y - original.y) * pt,
            w * scale,
            h * scale,
        ]
    }

    fn header(self) -> String {
        let mode = if self.overlay { "place" } else { "move" };
        format!(
            "#{mode}(dx: {:.2}mm, dy: {:.2}mm)[#block(width: {:.2}%)[#scale({:.2}%, reflow: true, origin: top + left)[// vez-layout\n",
            self.x, self.y, self.percent, self.percent
        )
    }
    pub fn wrap(self, body: &str) -> String {
        if self == Self::default() {
            return body.to_owned();
        }
        format!("{}{body}\n]]]", self.header())
    }
    // Only undo our exact wrapper. Never overwrite custom parameters.
    pub fn parse(raw: &str) -> Option<(Self, &str)> {
        let header = raw.lines().next()?;
        if !header.ends_with("// vez-layout") {
            return Some((Self::default(), raw));
        }
        let (verb, tail) = header.split_once("(dx: ")?;
        let (x, tail) = tail.split_once("mm, dy: ")?;
        let (y, tail) = tail.split_once("mm)[#block(width: ")?;
        let (percent, _) = tail.split_once('%')?;
        let t = Self {
            x: x.parse().ok()?,
            y: y.parse().ok()?,
            percent: percent.parse().ok()?,
            overlay: verb == "#place",
        };
        if !(10.0..=400.).contains(&t.percent) || !t.x.is_finite() || !t.y.is_finite() {
            return None;
        }
        Some((t, raw.strip_prefix(&t.header())?.strip_suffix("\n]]]")?))
    }
    pub fn drag(mut self, delta: (f32, f32), size: (f32, f32), resize: bool, swap: bool) -> Self {
        if resize {
            let factor = 1.
                + (delta.0 * size.0 + delta.1 * size.1)
                    / (size.0 * size.0 + size.1 * size.1).max(1.);
            self.percent = (self.percent * factor).clamp(10., 400.);
        } else {
            self.x += delta.0 * 25.4 / 72.;
            self.y += delta.1 * 25.4 / 72.;
            self.overlay ^= swap;
        }
        self
    }
}

// Keep the actual source and labels intact. Links exist only in a short-lived
// compiler input. The emitted rectangles are indexed by these source ranges.
pub fn instrument(
    src: &str,
    selection: std::ops::Range<usize>,
    token: &str,
) -> (String, Vec<[usize; 2]>) {
    let mut marked = String::with_capacity(src.len());
    let mut list = Vec::new();
    let mut pos = 0;
    for [start, end] in ranges(src, selection) {
        let raw = &src[start..end];
        let Some((_, inner)) = Transform::parse(raw) else {
            continue;
        };
        let at = start + raw.find(inner).unwrap();
        marked.push_str(&src[pos..at]);
        marked.push_str(&format!(
            "#link(\"https://vez.invalid/{token}/{}\")[",
            list.len()
        ));
        marked.push_str(inner);
        if inner.ends_with("// end-vez-table") {
            marked.push('\n');
        }
        marked.push(']');
        pos = at + inner.len();
        list.push([start, end]);
    }
    marked.push_str(&src[pos..]);
    (marked, list)
}

pub fn blank_markup(text: &str, at: usize) -> bool {
    let (Some(before), Some(after)) = (text.get(..at), text.get(at..)) else {
        return false;
    };
    if !before.rsplit('\n').next().unwrap_or("").trim().is_empty()
        || !after.split('\n').next().unwrap_or("").trim().is_empty()
    {
        return false;
    }
    let tree = typst_syntax::parse(text);
    !LinkedNode::new(&tree).children().any(|c| {
        c.offset() < at && at < c.range().end && !matches!(c.kind(), K::Space | K::Parbreak)
    })
}

// Fall back to ordinary paste on ambiguous or overlarge input. Never evaluate
// a formula or markup copied from a sheet. Newlines within quoted cells are data.
pub fn table(raw: &str) -> Option<String> {
    if raw.len() > 1024 * 1024 || !raw.contains(['\t', '\n', '\r']) {
        return None;
    }
    let mut body = String::new();
    let (rows, width) = delimited(raw, '\t', |row, col, cell| {
        if col == 0 && row > 0 {
            body.push('\n')
        }
        body.push_str(if col == 0 { "  " } else { " " });
        body.push_str("[#text(\"");
        for c in cell.chars() {
            match c {
                '\\' => body.push_str("\\\\"),
                '"' => body.push_str("\\\""),
                '\t' => body.push_str("\\t"),
                '\n' => body.push_str("\\n"),
                _ => body.push(c),
            }
        }
        body.push_str("\")],");
    })?;
    if rows * width < 2 || body.len() > 2 * 1024 * 1024 {
        return None;
    }
    Some(format!("#table(\n  columns: {width},\n{body}\n)"))
}

pub(super) fn delimited(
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

// GPUI wraps the Windows DIB in a BMP header. Typst cannot read BMP.
// Decode on the background paste task only, with a bounded pixel budget.
pub fn chart_png(data: &[u8]) -> std::io::Result<Vec<u8>> {
    use std::io::{Cursor, Error};
    let mut reader = image::ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().map_err(Error::other)?;
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .map_err(Error::other)?;
    Ok(out.into_inner())
}

fn sheet_html(bytes: &[u8]) -> bool {
    bytes.windows(6).any(|s| s.eq_ignore_ascii_case(b"<table"))
        && [
            b"data-sheets-".as_slice(),
            b"google-sheets-html-origin",
            b"urn:schemas-microsoft-com:office:excel",
            b"mso-number-format",
            b"libreoffice",
        ]
        .iter()
        .any(|tag| {
            bytes
                .windows(tag.len())
                .any(|s| s.eq_ignore_ascii_case(tag))
        })
}

#[cfg(target_os = "windows")]
pub fn from_sheet() -> bool {
    use std::ffi::c_void;
    type Handle = *mut c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
        fn IsClipboardFormatAvailable(format: u32) -> i32;
        fn OpenClipboard(hwnd: Handle) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(format: u32) -> Handle;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalLock(mem: Handle) -> *const u8;
        fn GlobalUnlock(mem: Handle) -> i32;
        fn GlobalSize(mem: Handle) -> usize;
    }
    // SAFETY: only read a bounded prefix while the clipboard is open and the
    // HGLOBAL locked. No bytes or pointers escape, and ownership stays with Windows.
    unsafe {
        static FORMATS: std::sync::OnceLock<[u32; 4]> = std::sync::OnceLock::new();
        let formats = FORMATS.get_or_init(|| {
            ["Biff8", "Biff12", "XML Spreadsheet", "HTML Format"].map(|name| {
                RegisterClipboardFormatW(
                    name.encode_utf16().chain([0]).collect::<Vec<_>>().as_ptr(),
                )
            })
        });
        if formats[..3]
            .iter()
            .any(|&id| id != 0 && IsClipboardFormatAvailable(id) != 0)
        {
            return true;
        }
        let html = formats[3];
        if html == 0
            || IsClipboardFormatAvailable(html) == 0
            || OpenClipboard(std::ptr::null_mut()) == 0
        {
            return false;
        }
        let handle = GetClipboardData(html);
        let mut ok = false;
        if !handle.is_null() {
            let len = GlobalSize(handle).min(131072);
            let p = GlobalLock(handle);
            if !p.is_null() {
                ok = sheet_html(std::slice::from_raw_parts(p, len));
                GlobalUnlock(handle);
            }
        }
        CloseClipboard();
        ok
    }
}

#[cfg(not(target_os = "windows"))]
pub fn from_sheet() -> bool {
    false
}

#[test]
fn projected_bounds_respect_original_scale_and_touching_edges() {
    let original = Transform {
        percent: 50.,
        ..Default::default()
    };
    let moved = Transform {
        x: 25.4,
        ..Default::default()
    };
    let dst = moved.project(original, [0., 8., 40., 20.]);
    assert_eq!(dst, [72., 8., 80., 40.]);
    assert!(!overlaps(dst, [152., 10., 5., 6.]));
    assert!(!overlaps(dst, [90., 48., 5., 6.]));
    assert!(overlaps(dst, [151., 9., 20., 12.]));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sheet_and_paste() {
        assert!(sheet_html(b"<TABLE><td data-sheets-value=>"));
        assert!(!sheet_html(b"<table><td>code</td></table>"));
        assert!(blank_markup("a\n\nb", 2));
        assert!(!blank_markup("```\n\n```", 4));
        assert!(!blank_markup("body", 2));
        let s = table("名前\t測定\r\n\"改\r\n行\"\t\"a\"\"b\"\r\n").unwrap();
        assert_eq!(
            s,
            "#table(\n  columns: 2,\n  [#text(\"名前\")], [#text(\"測定\")],\n  [#text(\"改\\n行\")], [#text(\"a\\\"b\")],\n)"
        );
        assert!(
            table("=1+2\t#read(\"secret\")")
                .unwrap()
                .contains(r##"[#text("#read(\"secret\")")]"##)
        );
        for raw in ["hello\n", "a\tb\nc", "\"a\tb", "t\t\"a\"b"] {
            assert!(table(raw).is_none());
        }
    }
    #[test]
    fn transforms() {
        let original = "#figure(image(\"x\"), caption: [Test]) <fig>";
        let moved = Transform::default().drag((72., -36.), (80., 60.), false, true);
        let sized = moved.drag((40., 30.), (80., 60.), true, false);
        assert_eq!(
            sized,
            Transform {
                x: 25.4,
                y: -12.7,
                percent: 150.,
                overlay: true
            }
        );
        let wrapped = sized.wrap(original);
        assert_eq!(Transform::parse(&wrapped), Some((sized, original)));
        assert_eq!(ranges(&wrapped, 0..0), [[0, wrapped.len()]]);
        let (marked, _) = instrument(&wrapped, 0..0, "aa");
        assert!(marked.contains(&format!("#link(\"https://vez.invalid/aa/0\")[{original}]")));
        assert!(
            typst_syntax::parse(&marked)
                .errors_and_warnings()
                .0
                .is_empty()
        );
        assert_eq!(Transform::default().wrap(original), original);
        assert!(Transform::parse(&wrapped.replace("reflow: true", "reflow: false")).is_none());
    }
    #[test]
    fn bitmap_chart_becomes_png() {
        let mut bmp = std::io::Cursor::new(Vec::new());
        let original = image::RgbImage::from_pixel(40, 20, image::Rgb([25, 88, 156]));
        original
            .write_to(&mut bmp, image::ImageFormat::Bmp)
            .unwrap();
        let png = chart_png(bmp.get_ref()).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        assert_eq!(image::load_from_memory(&png).unwrap().to_rgb8(), original);
        assert!(chart_png(b"broken").is_err());
    }
    #[test]
    fn targets() {
        let s = "あ😀\n#let foo() = [#table([a])]\n#figure(image(\"x\"), caption: [hi]) <fig>\n// vez-table h x\n#table([t])\n// end-vez-table\n#align(center)[#grid([a])]\n#foo()";
        let list = ranges(s, s.len() - 6..s.len());
        let blocks: Vec<_> = list.iter().map(|[a, b]| &s[*a..*b]).collect();
        assert_eq!(
            blocks,
            [
                "#figure(image(\"x\"), caption: [hi]) <fig>",
                "// vez-table h x\n#table([t])\n// end-vez-table",
                "#grid([a])",
                "#foo()"
            ]
        );
    }
}
