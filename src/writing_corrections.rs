// SPDX-License-Identifier: GPL-3.0-or-later
//! Local, non-destructive corrections. All editor offsets are UTF-8 bytes.
use super::{paper_scan, preview_root, writing_files};
use anyhow::{Result, ensure};
use regex::Regex;
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path, sync::LazyLock};

const BUILTINS: &str = "align assert bibliography box cite circle columns emph enum equation figure grid heading hide highlight image include import link list math numbering outline page pagebreak par place rect ref section set show stack strong sub super table text underline upper lower v block linebreak footnote raw smallcaps stroke";
const MAX_LINE: usize = 8192;
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([#@])([\w:.-]{1,100})").unwrap());

pub fn line(
    before: impl Iterator<Item = char>,
    after: impl Iterator<Item = char>,
) -> Result<(String, usize)> {
    let left: Vec<_> = before
        .take_while(|c| *c != '\n')
        .take(MAX_LINE + 1)
        .collect();
    ensure!(left.len() <= MAX_LINE, "Choose a shorter line.");
    let room = MAX_LINE - left.len();
    let mut text: String = left.into_iter().rev().collect();
    let at = text.len();
    let mut rest = after.take_while(|c| !matches!(c, '\n' | '\r'));
    text.extend(rest.by_ref().take(room));
    ensure!(rest.next().is_none(), "Choose a shorter line.");
    Ok((text, at))
}

fn word(line: &str, at: usize) -> Option<(bool, usize, &str)> {
    let token = WORD
        .captures_iter(line)
        .find(|m| m.get(0).is_some_and(|s| s.start() <= at && at <= s.end()))?;
    let key = token.get(2)?;
    Some((&token[1] == "@", key.start(), key.as_str()))
}

pub fn needs_labels(line: &str, at: usize) -> bool {
    word(line, at).is_some_and(|(reference, _, _)| reference)
}

/// Only a correction at @key needs the labels. Do not index the workspace or
/// load assets. Follow literal local chapter edges and skip unreadable files.
pub fn labels(
    root: &Path,
    file: &Path,
    main: Option<&Path>,
    active: &str,
) -> Result<BTreeSet<String>> {
    let mut queue = Vec::new();
    if let Some(p) = main {
        queue.push(p.to_owned());
    }
    queue.push(file.to_owned());
    let mut visited = BTreeSet::new();
    let mut out = BTreeSet::new();
    let mut total = 0;
    while let Some(path) = queue.pop() {
        if !visited.insert(path.clone()) {
            continue;
        }
        ensure!(visited.len() <= 1500, "Too many chapters.");
        let saved;
        let source = if path == file {
            active
        } else {
            if !path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("typ"))
                || !preview_root::plain(root, &path)
                || !path.is_file()
            {
                continue;
            }
            saved = writing_files::read(&path)?;
            &saved
        };
        total += source.len();
        ensure!(total <= 32 << 20, "Chapters exceed 32 MiB.");
        for item in paper_scan::scan(source) {
            match item.kind {
                "label" if item.value.chars().count() <= 100 => {
                    out.insert(item.value);
                    if out.len() >= 4096 {
                        return Ok(out);
                    }
                }
                "include" | "import" => {
                    if let Some(p) =
                        preview_root::target(root, path.parent().unwrap_or(root), &item.value)
                    {
                        ensure!(queue.len() < 4096, "Too many chapter references.");
                        queue.push(p);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(out)
}

// A single row per comparison, and no work once all possible edits cost > 2.
fn distance(a: &[char], b: &str) -> usize {
    let mut row = [0usize; 101];
    if a.len() > 100 || a.len().abs_diff(b.chars().count()) > 2 {
        return 3;
    }
    for (i, v) in row.iter_mut().take(a.len() + 1).enumerate() {
        *v = i;
    }
    for (j, ch) in b.chars().enumerate() {
        let mut prev = row[0];
        row[0] = j + 1;
        let mut best = row[0];
        for (i, &other) in a.iter().enumerate() {
            let current = row[i + 1];
            row[i + 1] = (prev + usize::from(ch != other)).min(1 + current.min(row[i]));
            best = best.min(row[i + 1]);
            prev = current;
        }
        if best > 2 {
            return 3;
        }
    }
    row[a.len()]
}

pub fn suggest(line: &str, at: usize, start: usize, labels: &BTreeSet<String>) -> Vec<Value> {
    let mut out = Vec::new();
    let mut offer = |text: String| {
        if text != line && out.len() < 32 && !out.iter().any(|r: &Value| r["text"] == text) {
            out.push(json!({"start":start,"end":start+line.len(),"label":text,"text":text}));
        }
    };
    if let Some((reference, offset, key)) = word(line, at) {
        let token: Vec<_> = key.chars().collect();
        let names = labels
            .iter()
            .map(String::as_str)
            .filter(|_| reference)
            .chain(BUILTINS.split_whitespace().filter(|_| !reference));
        let mut choices: Vec<_> = names
            .map(|w| (distance(&token, w), w))
            .filter(|(d, _)| *d <= 2)
            .collect();
        choices.sort_unstable();
        if !choices.first().is_some_and(|(d, _)| *d == 0) {
            for (_, choice) in choices.into_iter().take(4) {
                offer(format!(
                    "{}{choice}{}",
                    &line[..offset],
                    &line[offset + key.len()..]
                ));
            }
        }
    }
    let mut stack = Vec::new();
    let (mut escaped, mut quoted, mut raw) = (false, false, false);
    let mut dollar = None;
    let mut greek = false;
    let mut spaces = 0;
    for (i, c) in line.char_indices() {
        if escaped {
            escaped = false;
            greek = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
            continue;
        }
        if !quoted && c == '`' {
            raw = !raw;
        }
        if raw {
            continue;
        }
        if c == '"' {
            quoted = !quoted;
            continue;
        }
        if quoted {
            continue;
        }
        if line[i..].starts_with("//") {
            return out;
        }
        if c == '$' {
            dollar = if dollar.is_some() { None } else { Some(i) };
        }
        if let Some(n) = "([{".find(c) {
            stack.push(")]}".as_bytes()[n] as char);
        } else if stack.last() == Some(&c) {
            stack.pop();
        }
        if dollar.is_some() && greek && c.is_ascii_alphabetic() && spaces < 24 {
            let mut fixed = line.to_owned();
            fixed.insert(i, ' ');
            offer(fixed);
            spaces += 1;
        }
        greek = matches!(c,'α'..='ω'|'Α'..='Ω');
    }
    if !raw && !escaped {
        let mut fixed = line.to_string();
        if quoted {
            fixed.push('"');
        }
        fixed.extend(stack.iter().rev());
        if let Some(at) = dollar {
            if line[at + 1..].starts_with(' ') && !fixed.ends_with(' ') {
                fixed.push(' ');
            }
            fixed.push('$');
        }
        offer(fixed);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn line_is_bounded_and_uses_byte_positions() -> Result<()> {
        assert_eq!(
            line("other\n😀日".chars().rev(), "x\r\nnext".chars())?,
            ("😀日x".to_owned(), 7)
        );
        assert!(line(std::iter::repeat('a'), "".chars()).is_err());
        assert!(line("".chars(), std::iter::repeat('a')).is_err());
        Ok(())
    }
    #[test]
    fn literal_chapter_labels_and_corrections() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let file = root.join("main.typ");
        std::fs::write(
            root.join("part.typ"),
            "Heading <fig-test> // <fake>\n#include \"main.typ\"",
        )?;
        let labels = labels(root, &file, None, "#include \"part.typ\"")?;
        assert_eq!(labels, BTreeSet::from(["fig-test".to_string()]));
        for (src, pos, result) in [
            ("#strnog[abc]", 4, "#strong[abc]"),
            ("#tabl", 4, "#table"),
            ("#strong[abc", 0, "#strong[abc]"),
            ("@fig-tset", 2, "@fig-test"),
            ("$x + y", 2, "$x + y$"),
            ("$πD$", 2, "$π D$"),
            ("😀 #tabl", 7, "😀 #table"),
            ("$ x", 1, "$ x $"),
            ("f(\"]", 0, "f(\"]\")"),
        ] {
            let rows = suggest(src, pos, 42, &labels);
            assert!(
                rows.iter()
                    .any(|r| r["text"] == result && r["start"] == 42 && r["end"] == 42 + src.len()),
                "{src}: {rows:?}"
            );
        }
        assert!(suggest("#strong // (", 2, 0, &labels).is_empty());
        assert!(needs_labels("@fig-tset", 4));
        assert!(!needs_labels("#strong", 3));
        Ok(())
    }
}
