// SPDX-License-Identifier: GPL-3.0-or-later
//! On-demand source index. Only follow literal includes inside the trusted tree.
//! The compiler owns the layout and diagnostics. Never infer a page from source order.
use super::preview_root;
use anyhow::{Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};
use typst_syntax::{LinkedNode, SyntaxKind as K, ast};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Heading,
    Figure,
    Table,
    Equation,
}
impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Heading => "Heading",
            Self::Figure => "Figure",
            Self::Table => "Table",
            Self::Equation => "Equation",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub path: Arc<PathBuf>,
    pub row: u32,
}
#[derive(Debug)]
pub struct Entry {
    pub at: Place,
    pub kind: Kind,
    pub label: Option<String>,
    pub title: String,
}
#[derive(Default, Debug)]
pub struct Index {
    pub entries: Vec<Entry>,
    pub uses: BTreeMap<String, Vec<Place>>,
    pub issues: Vec<(Place, String)>,
    pub incomplete: bool,
    labels: BTreeSet<String>,
    bibliography: bool,
    budget: usize,
    references: usize,
    visited: BTreeSet<PathBuf>,
}
const LIMIT: usize = 8192;
pub type Edits = BTreeMap<PathBuf, String>;

fn short(raw: &str) -> String {
    let trimmed =
        raw.trim_matches(|c: char| c.is_whitespace() || matches!(c, '[' | ']' | '$' | '=' | '"'));
    let mut out = String::new();
    for c in trimmed.chars().take(100) {
        if !c.is_whitespace() {
            out.push(c)
        } else if !out.ends_with(' ') {
            out.push(' ')
        }
    }
    out
}
fn has_table(n: &LinkedNode<'_>) -> bool {
    n.children().any(|c| {
        c.kind() == K::FuncCall
            && c.children()
                .next()
                .is_some_and(|name| name.leaf_text() == "table")
            || matches!(c.kind(), K::Args | K::ContentBlock | K::Markup) && has_table(&c)
    })
}
fn object(node: &LinkedNode<'_>, raw: &str) -> Option<(Kind, String)> {
    let source = || short(&raw[node.range()]);
    match node.kind() {
        K::Heading => Some((Kind::Heading, source())),
        K::Equation if node.cast::<ast::Equation>()?.block() => Some((Kind::Equation, source())),
        K::FuncCall => {
            let name = node.children().next()?;
            let what = match name.leaf_text().as_str() {
                "figure" if has_table(node) => Kind::Table,
                "figure" => Kind::Figure,
                "table" => Kind::Table,
                "eq" => Kind::Equation,
                _ => return None,
            };
            let caption = node
                .children()
                .find(|c| c.kind() == K::Args)
                .and_then(|args| {
                    args.children().find(|a| {
                        a.kind() == K::Named
                            && a.children()
                                .next()
                                .is_some_and(|i| i.leaf_text() == "caption")
                    })
                })
                .and_then(|cap| cap.children().last())
                .map(|body| short(&raw[body.range()]));
            Some((what, caption.unwrap_or_else(source)))
        }
        _ => None,
    }
}

struct Source<'a> {
    file: Arc<PathBuf>,
    text: &'a str,
    starts: Vec<usize>,
}
impl Source<'_> {
    fn at(&self, offset: usize) -> Place {
        Place {
            path: self.file.clone(),
            row: self.starts.partition_point(|&s| s < offset) as u32,
        }
    }
}

// The editor supplies iterators at the resolved native hover position.
// Look no further than a single label. The AST verifies it is a reference.
pub fn hover_key(
    left: impl Iterator<Item = char>,
    mut right: impl Iterator<Item = char>,
) -> Option<String> {
    let valid = |c: char| c.is_alphanumeric() || matches!(c, '-' | ':' | '_' | '.');
    let head = right.next()?;
    let mut prefix = Vec::new();
    if head != '@' {
        if !valid(head) {
            return None;
        }
        let mut left = left.take(128);
        loop {
            match left.next()? {
                '@' => break,
                c if valid(c) => prefix.push(c),
                _ => return None,
            }
        }
        prefix.reverse();
        prefix.push(head);
    }
    prefix.extend(right.take(128).take_while(|&c| valid(c)));
    if prefix.len() > 128 || prefix.is_empty() {
        return None;
    }
    Some(prefix.into_iter().collect())
}
impl Index {
    pub fn contains(&self, path: &Path) -> bool {
        self.visited.contains(path)
    }
    pub fn build(base: &Path, main: PathBuf, mut edits: Edits) -> Result<Self> {
        let mut index = Self {
            budget: 8 * 1024 * 1024,
            ..Default::default()
        };
        index.load(base, main, &mut edits, 0)?;
        for e in &index.entries {
            if e.kind == Kind::Heading {
                continue;
            }
            if let Some(key) = &e.label
                && !index.uses.contains_key(key)
            {
                index
                    .issues
                    .push((e.at.clone(), format!("No reference to <{key}>")));
            }
        }
        if !index.bibliography && !index.incomplete {
            for (key, places) in &index.uses {
                if !index.labels.contains(key) {
                    index
                        .issues
                        .push((places[0].clone(), format!("Check reference @{key}")));
                }
            }
        }
        Ok(index)
    }
    fn load(&mut self, base: &Path, path: PathBuf, edits: &mut Edits, depth: usize) -> Result<()> {
        ensure!(
            depth < 32 && self.visited.len() < 128,
            "Too many included files"
        );
        ensure!(
            preview_root::plain(base, &path)
                && path
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("typ")),
            "Invalid document path"
        );
        if !self.visited.insert(path.clone()) {
            self.incomplete = true;
            return Ok(());
        }
        let raw = if let Some(s) = edits.remove(&path) {
            s
        } else {
            let mut s = String::new();
            let f = std::fs::File::open(&path)?;
            ensure!(f.metadata()?.is_file(), "Expected a regular file");
            f.take(self.budget as u64 + 1).read_to_string(&mut s)?;
            s
        };
        ensure!(
            raw.len() <= self.budget,
            "Document exceeds the 8 MiB reference index limit"
        );
        self.budget -= raw.len();
        let src = Source {
            file: Arc::new(path),
            text: &raw,
            starts: raw.match_indices('\n').map(|(i, _)| i).collect(),
        };
        let tree = typst_syntax::parse(&raw);
        let mut stack = vec![(LinkedNode::new(&tree), false)];
        while let Some((n, nested)) = stack.pop() {
            ensure!(
                self.entries.len() + self.labels.len() + self.issues.len() + self.references
                    < LIMIT,
                "Too many document entries"
            );
            match n.kind() {
                K::Raw | K::Str => continue,
                K::ModuleInclude => {
                    let child = n.cast::<ast::ModuleInclude>().and_then(|i| {
                        let ast::Expr::Str(value) = i.source() else {
                            return None;
                        };
                        preview_root::target(base, src.file.parent()?, &value.get())
                    });
                    if let Some(file) = child {
                        if self.load(base, file, edits, depth + 1).is_err() {
                            self.incomplete = true
                        }
                    } else {
                        self.incomplete = true
                    }
                    continue;
                }
                K::LineComment | K::BlockComment | K::Text => {
                    let part = &src.text[n.range()];
                    for (i, _) in part.match_indices("TODO") {
                        if self.issues.len() >= LIMIT {
                            self.incomplete = true;
                            break;
                        }
                        if part[..i].ends_with(char::is_alphanumeric)
                            || part[i + 4..].starts_with(char::is_alphanumeric)
                        {
                            continue;
                        }
                        self.issues.push((
                            src.at(n.offset() + i),
                            short(part[i..].lines().next().unwrap_or("TODO")),
                        ));
                    }
                }
                K::Label => {
                    if let Some(label) = n.cast::<ast::Label>() {
                        let key = label.get();
                        if !self.labels.insert(key.to_owned()) {
                            self.issues
                                .push((src.at(n.offset()), format!("Duplicate label <{key}>")));
                        }
                    }
                }
                K::Ref => {
                    if let Some(r) = n.cast::<ast::Ref>() {
                        self.references += 1;
                        self.uses
                            .entry(r.target().to_owned())
                            .or_default()
                            .push(src.at(n.offset()));
                    }
                }
                K::FuncCall
                    if n.children()
                        .next()
                        .is_some_and(|i| i.leaf_text() == "bibliography") =>
                {
                    self.bibliography = true
                }
                _ => {}
            }
            let mut inside = nested;
            if !nested && let Some((kind, title)) = object(&n, &raw) {
                let label = n
                    .next_sibling()
                    .and_then(|s| s.cast::<ast::Label>().map(|l| l.get().to_owned()))
                    .or_else(|| {
                        (kind == Kind::Heading)
                            .then(|| {
                                n.children()
                                    .find(|c| c.kind() == K::Markup)?
                                    .children()
                                    .find_map(|c| {
                                        c.cast::<ast::Label>().map(|l| l.get().to_owned())
                                    })
                            })
                            .flatten()
                    });
                self.entries.push(Entry {
                    at: src.at(n.offset()),
                    kind,
                    label,
                    title,
                });
                inside = true;
            }
            stack.extend(n.children().rev().map(|c| (c, inside)));
        }
        Ok(())
    }
}

// A glyph emitted by a macro can point into the definition in Tinymist's
// source map. Resolve only a real definition and a unique call in the
// current document. If multiple tables share a header, use nearby cells.
pub struct Definition<'a> {
    file: &'a Path,
    raw: &'a str,
    name: &'a str,
    tree: typst_syntax::SyntaxNode,
}
pub fn definition<'a>(file: &'a Path, raw: &'a str, row: u32) -> Option<Definition<'a>> {
    let start = if row == 0 {
        0
    } else {
        raw.match_indices('\n').nth(row as usize - 1)?.0 + 1
    };
    if !raw[..start + raw[start..].split('\n').next()?.len()].contains("#let") {
        return None;
    }
    let end = start + raw[start..].split('\n').next()?.len();
    let tree = typst_syntax::parse(raw);
    let root = LinkedNode::new(&tree);
    let def = root
        .children()
        .find(|c| c.kind() == K::LetBinding && c.offset() <= end && c.range().end > start)?;
    let name = binding_name(&raw[def.range()])?;
    Some(Definition {
        file,
        raw,
        name,
        tree,
    })
}
// The compiler may return the space before a text span. Only correct
// within the reported row and only when exactly one literal matches.
pub fn literal_column(raw: &str, row: u32, reported: u32, word: &str, glyph: usize) -> Option<u32> {
    if word.chars().count() < 3 || word.contains(['\r', '\n']) {
        return None;
    }
    let line = raw.split('\n').nth(row as usize)?;
    let mut hits = line.match_indices(word);
    let (at, _) = hits.next()?;
    if hits.next().is_some() {
        return None;
    }
    let start = line[..at].encode_utf16().count() as u32;
    let edge = start.checked_sub(1) == Some(reported) && line[..at].ends_with(char::is_whitespace);
    if !edge && !(start..start + word.encode_utf16().count() as u32).contains(&reported) {
        return None;
    }
    let (inside, _) = word.char_indices().nth(glyph)?;
    let col = start + word[..inside].encode_utf16().count() as u32;
    (col != reported).then_some(col)
}
fn binding_name(def: &str) -> Option<&str> {
    let name = def
        .strip_prefix("let")?
        .trim_start()
        .split_once('(')?
        .0
        .trim();
    (!name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-')))
    .then_some(name)
}
fn called_name<'a>(node: &LinkedNode<'_>, raw: &'a str) -> Option<&'a str> {
    if node.kind() != K::FuncCall {
        return None;
    }
    let callee = node.children().next()?;
    (callee.kind() == K::Ident).then(|| &raw[callee.range()])
}

// A short, bounded context from the visible page is enough to distinguish
// most generated rows. A closer piece of evidence outweighs all farther ones.
fn matches_value<'a>(text: &'a str, value: &'a str) -> impl Iterator<Item = usize> + 'a {
    let numeric = is_number(value);
    text.match_indices(value).filter_map(move |(at, _)| {
        let left = &text[..at];
        let right = &text[at + value.len()..];
        if numeric
            && (left.ends_with(|c: char| c.is_ascii_digit() || matches!(c, '.' | '+' | '-' | '−'))
                || right.starts_with(|c: char| c.is_ascii_digit() || c == '.')
                || right.strip_prefix(['e', 'E']).is_some_and(|n| {
                    n.trim_start_matches(['-', '+'])
                        .starts_with(|c: char| c.is_ascii_digit())
                })
                || (left.ends_with(['e', 'E'])
                    && left[..left.len() - 1].ends_with(|c: char| c.is_ascii_digit())))
        {
            return None;
        }
        Some(at)
    })
}

fn is_number(text: &str) -> bool {
    text.trim_start_matches(['+', '-', '−'])
        .starts_with(|c: char| c.is_ascii_digit())
}

#[cfg(test)]
fn best_call<'a>(
    def: &Definition<'a>,
    files: impl Iterator<Item = (&'a Path, &'a str)>,
    nearby: &[String],
    glyph: usize,
) -> Option<(PathBuf, u32, u32)> {
    resolve_call(def, files, nearby, glyph, nearby.len())
}

pub fn resolve_call<'a>(
    def: &Definition<'a>,
    files: impl Iterator<Item = (&'a Path, &'a str)>,
    nearby: &[String],
    glyph: usize,
    same_row: usize,
) -> Option<(PathBuf, u32, u32)> {
    let words: Vec<_> = nearby
        .iter()
        .take(24)
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    let clicked = *words.first()?;
    let mut wrappers = Vec::new();
    let mut calls = Vec::new();
    // Reuse the tree parsed to identify the definition. Parse additional
    // open buffers only if the click actually reached a definition.
    let sources = std::iter::once((def.file, def.raw, Some(&def.tree)))
        .chain(files.map(|(file, raw)| (file, raw, None)));
    for (path, raw, existing) in sources {
        let parsed;
        let tree = if let Some(tree) = existing {
            tree
        } else {
            parsed = typst_syntax::parse(raw);
            &parsed
        };
        let root = LinkedNode::new(tree);
        let mut stack = Vec::new();
        for node in root.children() {
            // Keep the outer function when a helper is nested inside it.
            let owner = (node.kind() == K::LetBinding)
                .then(|| binding_name(&raw[node.range()]))
                .flatten();
            if node.kind() == K::LetBinding && owner.is_none() {
                continue;
            }
            stack.push(node);
            while let Some(n) = stack.pop() {
                if let Some(callee) = called_name(&n, raw) {
                    if let Some(owner) = owner {
                        wrappers.push((owner, callee));
                    } else {
                        calls.push((callee, path, raw, n.range()));
                    }
                }
                stack.extend(n.children());
            }
        }
    }
    let mut names = BTreeSet::from([def.name]);
    for _ in 0..8 {
        let added = wrappers
            .iter()
            .filter_map(|(outer, inner)| names.contains(*inner).then_some(*outer))
            .collect::<Vec<_>>();
        let previous = names.len();
        names.extend(added);
        if names.len() == previous {
            break;
        }
    }

    let mut winner = None;
    let mut top = None;
    for (callee, path, raw, range) in calls {
        if !names.contains(callee) {
            continue;
        }
        let start = range.start + callee.len();
        let call = &raw[start..range.end];
        let score = |text: &str, limit: usize| {
            words.iter().take(limit).fold(0u32, |bits, s| {
                bits * 2 + u32::from(matches_value(text, s).next().is_some())
            })
        };
        let Some(value) = words
            .iter()
            .copied()
            .find(|s| matches_value(call, s).next().is_some())
        else {
            continue;
        };
        // A numeric cell must match exactly. A neighboring label alone
        // cannot corroborate a rounded or computed number.
        if value != clicked && is_number(clicked) {
            continue;
        }
        // For a literal cell, rows above and below must not break a tie.
        // For a generated header they can still identify its call site.
        let limit = if value == clicked {
            same_row.max(1)
        } else {
            words.len()
        };
        let context = score(call, limit);
        let mut positions = matches_value(call, value);
        // Do not spend unbounded time scoring large generated arrays.
        let mut rows = 0;
        for at in positions.by_ref().take(64) {
            let row_start = call[..at].rfind('\n').map_or(0, |n| n + 1);
            let row = call[row_start..].split('\n').next()?;
            let rank = (value == clicked, score(row, limit), context);
            let inside = if value == clicked {
                value.char_indices().nth(glyph).map_or(0, |(at, _)| at)
            } else {
                0
            };
            if top.is_none_or(|best| rank > best) {
                top = Some(rank);
                winner = Some((path, start + at + inside, raw));
            } else if top == Some(rank) {
                winner = None;
            }
            rows += 1;
        }
        if rows == 64 && positions.next().is_some() {
            return None;
        }
    }
    let (file, offset, raw) = winner?;
    let before = &raw[..offset];
    Some((
        file.to_owned(),
        before.matches('\n').count() as u32,
        before.rsplit('\n').next()?.encode_utf16().count() as u32,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn table_click_uses_the_matching_call_and_avoids_shared_headers() {
        let raw = "#let results(x) = table(\n columns: 1, [距離], x)\n#results([0.31415])\n// #results([0.27182])\n#results([0.27182])";
        let path = Path::new("report.typ");
        let def = definition(path, raw, 1).unwrap();
        assert_eq!(def.name, "results");
        assert!(definition(path, raw, 2).is_none());
        let lookup = |words: &[String]| best_call(&def, std::iter::empty(), words, 0);
        assert!(lookup(&["距離".into()]).is_none());
        let (_, row, col) = lookup(&["距離".into(), "0.27182".into()]).unwrap();
        assert_eq!((row, col), (4, 10));
        assert!(lookup(&["0.271".into()]).is_none());
    }

    #[test]
    fn adjacent_table_headers_use_the_nearest_distinguishing_cell() {
        // In the second header's neighborhood the first table's value
        // is still visible. Tinymist maps both headers to row zero.
        let raw =
            "#let results(x)=table(columns:1,[距離],x)\n#results([0.31415])\n\n#results([0.27182])";
        let def = definition(Path::new("章.typ"), raw, 0).unwrap();
        for (words, line) in [
            (vec!["距離".into(), "0.31415".into()], 1),
            (vec!["距離".into(), "0.27182".into(), "0.31415".into()], 3),
        ] {
            let (_, row, col) = best_call(&def, std::iter::empty(), &words, 0).unwrap();
            assert_eq!((row, col), (line, 10));
        }
    }

    #[test]
    fn generated_cells_resolve_through_a_wrapper_across_files() {
        let macros = "#let grid(rows) = { let cell(x) = text(x); rows.map(cell) }\n#let flow(rows) = grid(rows)";
        let chapter = "#grid((\"A|0.932\",))\n#flow((\"実測|0.428\",))";
        let def = definition(Path::new("lib.typ"), macros, 0).unwrap();
        let files = [(Path::new("章.typ"), chapter)];
        let found = best_call(&def, files.into_iter(), &["0.428".into(), "実測".into()], 0);
        assert_eq!(found, Some((PathBuf::from("章.typ"), 1, 11)));
    }

    #[test]
    fn repeated_cells_require_distinguishing_context() {
        let path = Path::new("paper.typ");
        let raw = "#tab((\"A|0.428\",\n\"B|0.428\",))";
        let def = definition(Path::new("lib.typ"), "#let tab(x) = text(x)", 0).unwrap();
        let lookup = |words: &[String]| best_call(&def, [(path, raw)].into_iter(), words, 0);
        assert_eq!(
            lookup(&["0.428".into(), "B".into()]),
            Some((path.to_owned(), 1, 3))
        );
        assert!(lookup(&["0.428".into()]).is_none());
        assert!(lookup(&["0.42".into()]).is_none());
        assert!(lookup(&["0.42".into(), "B".into()]).is_none());
    }

    #[test]
    fn correct_only_an_unambiguous_literal_on_the_reported_line() {
        let prefix = "星空🌠の観測 $x^2 + y^2$ ";
        let raw = format!("他の行\n{prefix}North\nNorth North");
        assert_eq!(literal_column(&raw, 1, 19, "North", 0), Some(20));
        assert_eq!(literal_column(&raw, 1, 20, "North", 3), Some(23));
        assert_eq!(literal_column(&raw, 1, 13, "North", 0), None);
        assert_eq!(literal_column(&raw, 2, 0, "North", 1), None);
        assert_eq!(literal_column("🔭春の星図", 0, 0, "🔭春の星図", 2), Some(3));
    }

    #[test]
    fn duplicate_values_ignore_unrelated_rows() {
        let file = Path::new("chapter.typ");
        let def = definition(Path::new("lib.typ"), "#let grid(x)=text(x)", 0).unwrap();
        let raw = "#grid((\"北|1.50\",\n\"南|1.50\",))";
        let words = vec!["1.50".into(), "南".into()];
        let at = |n| resolve_call(&def, [(file, raw)].into_iter(), &words, 2, n);
        assert!(at(1).is_none());
        assert_eq!(at(2), Some((file.to_owned(), 1, 5)));
    }

    #[test]
    fn numeric_click_never_matches_a_different_sign_or_exponent() {
        let file = Path::new("input.typ");
        let def = definition(Path::new("lib.typ"), "#let tab(x)=text(x)", 0).unwrap();
        for value in ["-2.5", "−2.5", "12.5", "2.50", "2.5e3"] {
            let raw = format!("#tab((\"北|{value}\",))");
            assert!(
                best_call(
                    &def,
                    [(file, raw.as_str())].into_iter(),
                    &["2.5".into(), "北".into()],
                    0
                )
                .is_none(),
                "{value}"
            );
        }
    }

    #[test]
    fn glyph_offset_converts_to_a_utf16_source_column() {
        let raw = "#tab((\"🌡実測|0.428\",))";
        let file = Path::new("input.typ");
        let def = definition(Path::new("lib.typ"), "#let tab(x) = text(x)", 0).unwrap();
        let found = best_call(&def, [(file, raw)].into_iter(), &["0.428".into()], 2);
        let column = raw[..raw.find("428").unwrap()].encode_utf16().count() as u32;
        assert_eq!(found, Some((file.to_owned(), 0, column)));
    }

    #[test]
    fn hovering_inside_a_reference_does_not_scan_the_document() {
        for pos in 0.."@fig-2".len() {
            let (l, r) = "@fig-2 ".split_at(pos);
            assert_eq!(
                hover_key(l.chars().rev(), r.chars()).as_deref(),
                Some("fig-2")
            );
        }
        assert_eq!(hover_key("text ".chars().rev(), "formula".chars()), None);
    }
    #[test]
    fn figures_equations_tables_uses_and_unsaved_chapters() {
        let base = std::env::temp_dir().join(format!("zt-index-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let main = base.join("paper.typ");
        let chapter = base.join("結果.typ");
        std::fs::write(
            &main,
            "#include \"結果.typ\"\n@plot @plot @unknown\n// TODO check units\n`@table`",
        )
        .unwrap();
        std::fs::write(&chapter, "old").unwrap();
        let changed = "#figure(rect(), caption: [実験結果]) <plot>\n#figure(table([1])) <table>\n$ a = 3 $ <eq>\n#eq(2, $b$)\n// @table\n`TODO`";
        let idx = Index::build(
            &base,
            main.clone(),
            BTreeMap::from([(chapter.clone(), changed.to_string())]),
        )
        .unwrap();
        assert!(!idx.incomplete);
        assert!(idx.contains(&main) && idx.contains(&chapter));
        assert_eq!(
            idx.entries.iter().map(|e| e.kind).collect::<Vec<_>>(),
            [Kind::Figure, Kind::Table, Kind::Equation, Kind::Equation]
        );
        assert_eq!(idx.entries[0].title, "実験結果");
        assert_eq!(idx.uses["plot"].len(), 2);
        assert_eq!(idx.uses["plot"][0].row, 1);
        assert_eq!(idx.issues.len(), 4, "{:?}", idx.issues);
        assert!(idx.issues.iter().any(|(_, s)| s.contains("<table>")));
        assert!(idx.issues.iter().any(|(_, s)| s.contains("@unknown")));
        std::fs::write(
            &main,
            "#include \"../private.typ\"\n#include file\n#bibliography(\"a.bib\")\n@doe",
        )
        .unwrap();
        let idx = Index::build(&base, main.clone(), Edits::new()).unwrap();
        assert!(idx.incomplete && idx.issues.is_empty());
        std::fs::remove_file(main).unwrap();
        std::fs::remove_file(chapter).unwrap();
        std::fs::remove_dir(base).unwrap();
    }
}
