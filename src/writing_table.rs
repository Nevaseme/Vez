// SPDX-License-Identifier: GPL-3.0-or-later
//! A table edit is committed as one version-checked source replacement.
use super::paper_table::delimited;
use anyhow::{Context as _, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fmt::Write as _, ops::Range};
use typst_syntax::{LinkedNode, SyntaxKind as K};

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
pub fn from_sheet(raw: &str) -> Option<String> {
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

const START: &str = "// vez-table ";
const END: &str = "\n// end-vez-table";

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub rows: Vec<Vec<String>>,
    pub caption: String,
    pub label: String,
    pub fill: String,
    pub rule: String,
    pub align: String,
    pub header: bool,
    pub merges: Vec<[usize; 4]>,
}

/// A replacement for a particular document snapshot. The host must still check
/// the document identity and version before applying the single edit.
#[derive(Debug)]
pub struct TableEdit {
    range: Range<usize>,
    leading: bool,
    trailing: bool,
}

impl TableEdit {
    /// Offsets are UTF-8 bytes. None lets the host explain an unsuitable cursor
    /// position in its own language. No source text is retained by the dialog.
    pub fn prepare(
        text: &str,
        selection: Range<usize>,
        insert: bool,
    ) -> Result<Option<(Table, Self)>> {
        ensure!(text.get(selection.clone()).is_some(), "Invalid selection");
        let at = selection.start;
        let (table, range) = if !insert && let Some(found) = Table::at(text, at)? {
            found
        } else {
            if !insert && (!selection.is_empty() || !blank_markup(text, at)) {
                return Ok(None);
            }
            (Table::new(vec![vec![String::new()]]), selection)
        };
        Ok(Some((
            table,
            Self {
                leading: range.start > 0 && !text[..range.start].ends_with('\n'),
                trailing: !text[range.end..].starts_with('\n'),
                range,
            },
        )))
    }

    /// Complete the replacement with the validated output of Table::source.
    pub fn replacement(self, mut code: String) -> (Range<usize>, String) {
        if self.leading {
            code.insert(0, '\n');
        }
        if self.trailing {
            code.push('\n');
        }
        (self.range, code)
    }
}

fn dimensions(rows: &[Vec<String>]) -> Result<(usize, usize)> {
    let width = rows.first().context("Empty table")?.len();
    size(rows.len(), width)?;
    ensure!(rows.iter().all(|r| r.len() == width), "Invalid table size");
    Ok((rows.len(), width))
}

fn literal(value: &str) -> String {
    let mut s = String::with_capacity(value.len() + 2);
    s.push('"');
    for c in value.chars() {
        match c {
            '\\' => s.push_str("\\\\"),
            '"' => s.push_str("\\\""),
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '\t' => s.push_str("\\t"),
            c if c.is_control() => write!(s, "\\u{{{:x}}}", c as u32).unwrap(),
            c => s.push(c),
        }
    }
    s.push('"');
    s
}

fn size(r: usize, c: usize) -> Result<()> {
    ensure!(
        (1..=5000).contains(&r) && (1..=100).contains(&c) && r * c <= 50000,
        "Use up to 5,000 rows, 100 columns and 50,000 cells."
    );
    Ok(())
}
impl Table {
    pub fn new(rows: Vec<Vec<String>>) -> Self {
        Self {
            rows,
            caption: String::new(),
            label: String::new(),
            fill: String::new(),
            rule: "0.5".into(),
            align: "auto".into(),
            header: false,
            merges: vec![],
        }
    }
    pub fn import(raw: &str, separator: char) -> Result<Vec<Vec<String>>> {
        let mut rows: Vec<Vec<String>> = vec![];
        delimited(
            raw.trim_start_matches('\u{feff}'),
            separator,
            |r, c, text| {
                if c == 0 {
                    rows.push(vec![]);
                }
                rows[r].push(text)
            },
        )
        .context("Use rectangular CSV or TSV data up to 1 MiB.")?;
        Ok(rows)
    }
    pub fn resize(&mut self, r: usize, c: usize) -> Result<()> {
        size(r, c)?;
        ensure!(
            self.merges.is_empty(),
            "Clear merged cells before resizing."
        );
        self.rows.resize_with(r, Vec::new);
        for row in &mut self.rows {
            row.resize_with(c, String::new);
        }
        Ok(())
    }
    pub fn paste(&mut self, r: usize, c: usize, data: Vec<Vec<String>>) -> Result<()> {
        let (rows, cols) = dimensions(&self.rows)?;
        let (height, width) = dimensions(&data)?;
        let nr = rows.max(r.checked_add(height).context("Invalid row")?);
        let nc = cols.max(c.checked_add(width).context("Invalid column")?);
        self.resize(nr, nc)?;
        for (i, row) in data.into_iter().enumerate() {
            for (j, x) in row.into_iter().enumerate() {
                self.rows[r + i][c + j] = x;
            }
        }
        Ok(())
    }
    pub fn move_column(&mut self, col: usize, direction: isize) -> Result<usize> {
        let target = col
            .checked_add_signed(direction)
            .context("Already at the first column.")?;
        let (_, width) = dimensions(&self.rows)?;
        ensure!(col < width && target < width, "Outside the table.");
        ensure!(
            self.merges.iter().all(|&[_, left, _, right]| {
                (left..=right).contains(&col) == (left..=right).contains(&target)
                    && left != col
                    && left != target
            }),
            "Unmerge the affected cells before moving this column."
        );
        for row in &mut self.rows {
            row.swap(col, target);
        }
        Ok(target)
    }
    pub fn transpose(&mut self) -> Result<()> {
        let (rows, columns) = dimensions(&self.rows)?;
        size(columns, rows)?;
        ensure!(
            self.merges.is_empty(),
            "Clear merged cells before transposing."
        );
        let mut out = (0..columns)
            .map(|_| Vec::with_capacity(rows))
            .collect::<Vec<_>>();
        for row in self.rows.drain(..) {
            for (col, cell) in row.into_iter().enumerate() {
                out[col].push(cell)
            }
        }
        self.rows = out;
        Ok(())
    }
    fn body(&self, plain: bool) -> Result<String> {
        let (n, cols) = dimensions(&self.rows)?;
        ensure!(
            self.rows.iter().flatten().map(String::len).sum::<usize>() <= 2 << 20,
            "Invalid table size"
        );
        ensure!(
            matches!(self.rule.as_str(), "0" | "0.5" | "1" | "1.5" | "2")
                && matches!(self.align.as_str(), "auto" | "left" | "center" | "right")
                && (self.fill.is_empty()
                    || self.fill.len() == 6 && self.fill.bytes().all(|b| b.is_ascii_hexdigit())),
            "Invalid table style"
        );
        ensure!(
            self.label
                .chars()
                .all(|c| c.is_alphanumeric() || "_-:".contains(c)),
            "Use letters, digits, _, - or : in a label."
        );
        let mut covered = vec![None; n * cols];
        for &[r, c, y, x] in &self.merges {
            ensure!(
                r <= y && y < n && c <= x && x < cols && !(self.header && r == 0 && y > 0),
                "Invalid merged range"
            );
            for i in r..=y {
                for j in c..=x {
                    let first = i == r && j == c;
                    let at = &mut covered[i * cols + j];
                    ensure!(
                        at.is_none() && (first || self.rows[i][j].is_empty()),
                        "Only empty cells can be merged into another cell."
                    );
                    *at = Some(if first {
                        (y - r + 1, x - c + 1)
                    } else {
                        (0, 0)
                    });
                }
            }
        }
        let mut s = format!("#table(\n  columns: {cols},\n");
        if !plain {
            let stroke = if self.rule == "0" {
                "none".into()
            } else {
                format!("{}pt", self.rule)
            };
            writeln!(s, "  stroke: {stroke},")?;
            if self.align != "auto" {
                writeln!(s, "  align: {},", self.align)?;
            }
            if !self.fill.is_empty() {
                writeln!(
                    s,
                    "  fill: (x, y) => if y == 0 {{ rgb(\"#{}\") }},",
                    self.fill
                )?;
            }
        }
        for (r, row) in self.rows.iter().enumerate() {
            let header = r == 0 && self.header;
            let mut first = true;
            for (c, cell) in row.iter().enumerate() {
                let merge = covered[r * cols + c];
                if merge == Some((0, 0)) {
                    continue;
                }
                if first {
                    first = false;
                    s.push_str("  ");
                    if header {
                        s.push_str("table.header(")
                    }
                } else {
                    s.push_str(", ")
                }
                if let Some((h, w)) = merge {
                    write!(s, "table.cell(rowspan: {h}, colspan: {w}, ")?;
                }
                s.push_str("[#text(");
                if header {
                    s.push_str("weight: \"bold\", ")
                }
                s.push_str(&literal(cell));
                s.push_str(")]");
                if merge.is_some() {
                    s.push(')')
                }
            }
            if !first {
                if header {
                    s.push(')')
                }
                s.push_str(",\n")
            }
        }
        s.push(')');
        if !self.caption.is_empty() || !self.label.is_empty() {
            s = format!("#figure(\n  {}", &s[1..]);
            if !self.caption.is_empty() {
                write!(s, ",\n  caption: [#text({})]", literal(&self.caption))?;
            }
            s.push_str("\n)");
            if !self.label.is_empty() {
                write!(s, " <{}>", self.label)?;
            }
        }
        ensure!(s.len() <= 2 << 20, "Table output exceeds 2 MiB.");
        Ok(s)
    }
    pub fn source(&self) -> Result<String> {
        let plain = !self.header
            && self.merges.is_empty()
            && self.caption.is_empty()
            && self.label.is_empty()
            && self.fill.is_empty()
            && self.rule == "0.5"
            && self.align == "auto";
        let body = self.body(plain)?;
        if plain {
            return Ok(body);
        }
        // Preserve the existing Windows table format, including the order of fields.
        let state = STANDARD.encode(serde_json::to_vec(self)?);
        ensure!(state.len() <= 1 << 20, "Styled table is too large.");
        Ok(format!(
            "{START}{:x} {state}\n{body}{END}",
            Sha256::digest(body.as_bytes())
        ))
    }

    pub fn at(text: &str, cursor: usize) -> Result<Option<(Self, Range<usize>)>> {
        ensure!(text.is_char_boundary(cursor), "Invalid selection");
        let before = &text[..cursor];
        let line = before.rfind('\n').map_or(0, |i| i + 1);
        if let Some(start) = text[line..]
            .starts_with(START)
            .then_some(line)
            .or_else(|| text[..line].rfind(START))
            .filter(|&a| a == 0 || text.as_bytes()[a - 1] == b'\n')
        {
            let tail = &text[start..];
            if let Some(stop) = tail.find(END)
                && cursor <= start + stop + END.len()
            {
                let (marker, code) = tail[..stop]
                    .split_once('\n')
                    .context("Missing table source")?;
                let (hash, state) = marker[START.len()..]
                    .split_once(' ')
                    .context("Invalid table marker")?;
                ensure!(
                    state.len() <= 1 << 20
                        && hash == format!("{:x}", Sha256::digest(code.as_bytes())),
                    "This table was edited in the source. Keep your changes there."
                );
                let data: Self = serde_json::from_slice(&STANDARD.decode(state)?)?;
                ensure!(
                    data.body(false)? == code,
                    "The table does not match its source."
                );
                return Ok(Some((data, start..start + stop + END.len())));
            }
            ensure!(tail.contains(END), "Incomplete table.");
        }
        let end = text[line..].find('\n').map_or(text.len(), |i| line + i);
        let Some(start) = text[..end].rfind("#table(").filter(|&s| s <= cursor) else {
            return Ok(None);
        };
        let tail = &text[start..];
        let Some(stop) = tail.find("\n)") else {
            return Ok(None);
        };
        if cursor > start + stop + 2 || stop > 2 << 20 {
            return Ok(None);
        }
        let body = &tail[..stop + 2];
        let Some(head) = body
            .strip_prefix("#table(\n")
            .and_then(|s| s.trim_start_matches([' ', '\t']).strip_prefix("columns: "))
        else {
            return Ok(None);
        };
        let (width, rest) = head.split_once(",\n").context("Missing columns")?;
        let width = width.parse::<usize>()?;
        size(1, width)?;
        let mut rows = vec![];
        for line in rest.lines().take_while(|l| *l != ")") {
            size(rows.len() + 1, width)?;
            let mut row = vec![];
            let mut remaining = line;
            for _ in 0..width {
                let raw = remaining
                    .trim_start()
                    .strip_prefix("[#text(")
                    .context("Edit custom table expressions in the source.")?;
                let mut decoder = serde_json::Deserializer::from_str(raw).into_iter::<String>();
                row.push(decoder.next().context("Missing table cell")??);
                remaining = raw[decoder.byte_offset()..]
                    .strip_prefix(")],")
                    .context("Invalid cell")?;
            }
            ensure!(remaining.is_empty(), "Invalid table row");
            rows.push(row);
        }
        let table = Self::new(rows);
        ensure!(
            table
                .body(true)?
                .lines()
                .map(str::trim_start)
                .eq(body.lines().map(str::trim_start)),
            "Keep custom formatting in the source."
        );
        Ok(Some((table, start..start + body.len())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moving_columns_preserves_rows_and_protects_merged_cells() -> Result<()> {
        let mut grid = Table::new(Table::import("a\tb\tc\n1\t2\t", '\t')?);
        assert!(grid.move_column(0, -1).is_err());
        assert!(grid.move_column(2, 1).is_err());
        assert_eq!(grid.move_column(0, 1)?, 1);
        assert_eq!(grid.rows[0], ["b", "a", "c"]);
        assert_eq!(grid.rows[1], ["2", "1", ""]);
        grid.merges.push([1, 1, 1, 2]);
        let before = grid.source()?;
        assert!(grid.move_column(1, -1).is_err());
        assert_eq!(grid.source()?, before);
        grid.merges.clear();
        assert_eq!(grid.move_column(1, -1)?, 0);
        assert_eq!(grid.rows[1], ["1", "2", ""]);
        Ok(())
    }
    #[test]
    fn spreadsheet_paste_is_literal() {
        assert!(blank_markup("a\n\nb", 2));
        assert!(!blank_markup("```\n\n```", 4));
        assert!(!blank_markup("body", 2));
        let s = from_sheet("名前\t測定\r\n\"改\r\n行\"\t\"a\"\"b\"\r\n").unwrap();
        assert_eq!(
            s,
            "#table(\n  columns: 2,\n  [#text(\"名前\")], [#text(\"測定\")],\n  [#text(\"改\\n行\")], [#text(\"a\\\"b\")],\n)"
        );
        assert!(
            from_sheet("=1+2\t#read(\"secret\")")
                .unwrap()
                .contains(r##"[#text("#read(\"secret\")")]"##)
        );
        for raw in ["hello\n", "a\tb\nc", "\"a\tb", "t\t\"a\"b"] {
            assert!(from_sheet(raw).is_none());
        }
    }
    #[test]
    fn pasted_tables_are_lossless() -> Result<()> {
        let s = from_sheet("試料\t#evil()\n\"1\n2\"\t\"A\"\"B\"").unwrap();
        let indented = s.replace("\n  ", "\n    ");
        assert_eq!(
            Table::at(&indented, 4)?
                .context("No indented table")?
                .0
                .source()?,
            s
        );
        let (mut table, range) = Table::at(&s, 5)?.unwrap();
        assert_eq!(table.source()?, s);
        assert_eq!(range, 0..s.len());
        table.transpose()?;
        assert_eq!(table.rows[0][1], "1\n2");
        table.paste(1, 1, Table::import("1,\"2,3\"\n4,5", ',')?)?;
        assert_eq!(table.rows[1][2], "2,3");
        assert!(Table::import("a\tb\n1", '\t').is_err());
        assert!(table.resize(usize::MAX, 2).is_err());
        Ok(())
    }
    #[test]
    fn styles_are_data_never_code() -> Result<()> {
        let mut grid = Table::new(vec![
            vec!["a".into(), "b".into()],
            vec!["a".into(), "".into()],
        ]);
        grid.header = true;
        grid.caption = "試験 #panic()".into();
        grid.label = "tab-1".into();
        grid.fill = "00ffff".into();
        grid.merges.push([1, 0, 1, 1]);
        let source = grid.source()?;
        assert!(
            typst_syntax::parse(&source)
                .errors_and_warnings()
                .0
                .is_empty()
        );
        let pair = format!("{source}\n{source}");
        let (g, r) = Table::at(&pair, source.len() + 3)?.unwrap();
        assert_eq!(g.source()?, source);
        assert_eq!(r.start, source.len() + 1);
        assert!(Table::at(&source.replace("tab-1", "tab-2"), 15).is_err());
        grid.rows[1][1] = "do not discard".into();
        assert!(grid.source().is_err());
        grid.merges.clear();
        grid.fill = "0000\")".into();
        assert!(grid.source().is_err());
        assert!(Table::at("#table(\n  columns: 1,\n  [#calc.pi],\n)", 6).is_err());
        Ok(())
    }
}
