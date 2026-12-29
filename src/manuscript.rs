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
    unit_spaces: Option<BTreeMap<String, bool>>,
    visited: BTreeSet<PathBuf>,
}
const LIMIT: usize = 8192;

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
    pub fn build(
        base: &Path,
        main: PathBuf,
        mut snapshot: impl FnMut(&Path, usize) -> Result<Option<String>>,
        check_units: bool,
    ) -> Result<Self> {
        let mut index = Self {
            unit_spaces: check_units.then(BTreeMap::new),
            budget: 8 * 1024 * 1024,
            ..Default::default()
        };
        index.load(base, main, &mut snapshot, 0)?;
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
    fn load(
        &mut self,
        base: &Path,
        path: PathBuf,
        snapshot: &mut impl FnMut(&Path, usize) -> Result<Option<String>>,
        depth: usize,
    ) -> Result<()> {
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
        let raw = if let Some(s) = snapshot(&path, self.budget)? {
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
                        if self.load(base, file, snapshot, depth + 1).is_err() {
                            self.incomplete = true
                        }
                    } else {
                        self.incomplete = true
                    }
                    continue;
                }
                K::LineComment | K::BlockComment | K::Text => {
                    let part = &src.text[n.range()];
                    if n.kind() == K::Text
                        && let Some(seen) = &mut self.unit_spaces
                    {
                        for (i, ch) in part.char_indices() {
                            if !ch.is_ascii_digit() || self.issues.len() >= LIMIT {
                                continue;
                            }
                            let tail = &src.text[n.offset() + i + 1..];
                            if tail.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
                                continue;
                            }
                            let after = tail
                                .trim_start_matches([' ', '\u{a0}', '\u{202f}', '\u{2009}', '~']);
                            let unit = after
                                .split(|c: char| {
                                    !c.is_ascii_alphabetic()
                                        && !matches!(c, '°' | 'μ' | 'µ' | '%' | 'Ω')
                                })
                                .next()
                                .unwrap_or("");
                            if !matches!(
                                unit,
                                "mm" | "cm"
                                    | "km"
                                    | "mg"
                                    | "kg"
                                    | "mol"
                                    | "mmol"
                                    | "mL"
                                    | "ml"
                                    | "kPa"
                                    | "Pa"
                                    | "MPa"
                                    | "Hz"
                                    | "MHz"
                                    | "kHz"
                                    | "kW"
                                    | "mW"
                                    | "mV"
                                    | "mA"
                                    | "ms"
                                    | "ns"
                                    | "nm"
                                    | "μm"
                                    | "µm"
                                    | "°C"
                                    | "%"
                                    | "rpm"
                                    | "Ω"
                            ) {
                                continue;
                            }
                            let space = after.len() != tail.len();
                            if *seen.entry(unit.to_string()).or_insert(space) != space {
                                self.issues.push((
                                    src.at(n.offset() + i),
                                    format!("Check spacing before {unit}"),
                                ));
                            }
                        }
                    }
                    for (i, word) in part
                        .match_indices("TODO")
                        .chain(part.match_indices("FIXME"))
                    {
                        if self.issues.len() >= LIMIT {
                            self.incomplete = true;
                            break;
                        }
                        if part[..i].ends_with(char::is_alphanumeric)
                            || part[i + word.len()..].starts_with(char::is_alphanumeric)
                        {
                            continue;
                        }
                        self.issues.push((
                            src.at(n.offset() + i),
                            short(part[i..].lines().next().unwrap_or(word)),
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
                K::FuncCall => {
                    let Some(name) = n.children().next() else {
                        continue;
                    };
                    let problem = match name.leaf_text().as_str() {
                        "bibliography" => {
                            self.bibliography = true;
                            None
                        }
                        "todo" => Some("Review TODO"),
                        "highlight" => Some("Review highlighted passage"),
                        "figure"
                            if n.children()
                                .find(|c| c.kind() == K::Args)
                                .is_some_and(|args| {
                                    !args.children().any(|a| {
                                        a.kind() == K::Spread
                                            || (a.kind() == K::Named
                                                && a.children()
                                                    .next()
                                                    .is_some_and(|k| k.leaf_text() == "caption"))
                                    })
                                }) =>
                        {
                            Some("Check figure or table without a caption")
                        }
                        _ => None,
                    };
                    if let Some(msg) = problem {
                        self.issues.push((src.at(n.offset()), msg.to_string()));
                    }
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
    // With a long wrapped run Tinymist can report the start of the
    // paragraph. Only bridge plain prose on the same source line.
    let wrapped = reported < start
        && word.chars().count() >= 8
        && !line[..at].contains(['#', '$', '[', ']', '`', '@', '<', '>'])
        && !line[..at].contains("//");
    if !edge && !wrapped && !(start..start + word.encode_utf16().count() as u32).contains(&reported)
    {
        return None;
    }
    let (inside, _) = word.char_indices().nth(glyph)?;
    let col = start + word[..inside].encode_utf16().count() as u32;
    (col != reported).then_some(col)
}
fn binding_name(def: &str) -> Option<&str> {
    let decl = def.strip_prefix("let")?.trim_start();
    let prefix = decl.split_once('(')?.0.trim();
    let name = if let Some(name) = prefix.strip_suffix('=') {
        if !decl.contains("=>") {
            return None;
        }
        name.trim_end()
    } else {
        prefix
    };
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
    match callee.kind() {
        K::Ident => Some(&raw[callee.range()]),
        K::FieldAccess => Some(&raw[callee.children().last()?.range()]),
        _ => None,
    }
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
    def: &'a Definition<'a>,
    files: impl Iterator<Item = (&'a Path, &'a str)>,
    nearby: &[String],
    glyph: usize,
) -> Option<(PathBuf, u32, u32)> {
    resolve_call(def, files, nearby, glyph, nearby.len())
}

#[derive(Debug, PartialEq, Eq)]
pub struct Target {
    pub path: PathBuf,
    pub line: u32,
    pub col: u32,
    pub excerpt: String,
}

#[derive(Debug)]
pub enum Jump {
    Original,
    Blocked,
    Exact(Target),
    Choose(Vec<Target>),
}

fn target(path: &Path, raw: &str, offset: usize) -> Target {
    let before = &raw[..offset];
    let line = before.matches('\n').count() as u32;
    let prefix = before.rsplit('\n').next().unwrap_or_default();
    let start = prefix.char_indices().rev().nth(20).map_or(0, |(i, _)| i);
    let text = &raw[offset - prefix.len() + start..];
    let excerpt = short(text.lines().next().unwrap_or_default());
    Target {
        path: path.to_owned(),
        line,
        col: prefix.encode_utf16().count() as u32,
        excerpt,
    }
}

// No directory traversal. Only the reported file and literal dependencies of
// the preview root are read. Open buffers are snapshots taken at click time.
pub fn resolve_jump(
    base: &Path,
    root: &Path,
    reported: &Path,
    line: u32,
    col: u32,
    hit: &super::live_pages::delta::Click,
    mut snapshot: impl FnMut(&Path) -> Option<String>,
) -> Jump {
    let mut budget = 8 * 1024 * 1024usize;
    let mut read = |path: &Path| -> Option<String> {
        let local = path.strip_prefix(base).ok()?;
        if !path.extension()?.eq_ignore_ascii_case("typ")
            || !local
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            return None;
        }
        // Root and reported buffers are already open in this project.
        // Still check every inferred path and every disk read for symlinks.
        let edit = snapshot(path);
        if (edit.is_none() || (path != root && path != reported))
            && !preview_root::plain(base, path)
        {
            return None;
        }
        let raw = if let Some(edit) = edit {
            edit
        } else {
            let file = std::fs::File::open(path).ok()?;
            let meta = file.metadata().ok()?;
            if !meta.is_file() || meta.len() > budget as u64 {
                return None;
            }
            let mut s = String::new();
            file.take(budget as u64 + 1).read_to_string(&mut s).ok()?;
            s
        };
        budget = budget.checked_sub(raw.len())?;
        Some(raw)
    };
    let Some(raw) = read(reported) else {
        return Jump::Original;
    };
    let Some(def) = definition(reported, &raw, line) else {
        if let Some(word) = hit.words.first()
            && let Some(column) = literal_column(&raw, line, col, word, hit.offset)
        {
            return Jump::Exact(Target {
                path: reported.to_owned(),
                line,
                col: column,
                excerpt: String::new(),
            });
        }
        return Jump::Original;
    };
    let mut files = BTreeMap::new();
    let mut pending = BTreeSet::new();
    if root != reported || raw.contains("include") || raw.contains("import") {
        pending.insert(root.to_owned());
    }
    let mut seen = BTreeSet::new();
    let mut complete = true;
    while let Some(path) = pending.pop_first() {
        if !seen.insert(path.clone()) {
            continue;
        }
        if seen.len() > 128 {
            complete = false;
            break;
        }
        let text = if path == reported {
            &raw
        } else {
            let Some(s) = read(&path) else {
                complete = false;
                continue;
            };
            if !s.contains('#') {
                continue;
            }
            files.entry(path.clone()).or_insert(s)
        };
        if path == reported || text.contains("include") || text.contains("import") {
            let parsed;
            let tree = if path == reported {
                &def.tree
            } else {
                parsed = typst_syntax::parse(text);
                &parsed
            };
            let mut stack = vec![LinkedNode::new(tree)];
            while let Some(n) = stack.pop() {
                let expr = match n.kind() {
                    K::ModuleInclude => n.cast::<ast::ModuleInclude>().map(|n| n.source()),
                    K::ModuleImport => n.cast::<ast::ModuleImport>().map(|n| n.source()),
                    _ => {
                        stack.extend(n.children());
                        continue;
                    }
                };
                let Some(ast::Expr::Str(s)) = expr else {
                    if n.kind() == K::ModuleInclude {
                        complete = false;
                    }
                    continue;
                };
                let value = s.get();
                if value.starts_with('@') {
                    continue;
                }
                if let Some(p) = preview_root::target(base, path.parent().unwrap_or(base), &value)
                    && pending.len() < 128
                    && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("typ"))
                {
                    pending.insert(p);
                } else {
                    complete = false;
                }
            }
        }
    }
    // Keep the source strings but only one included file's syntax tree
    // at a time. Chapters without imports/includes are parsed just once.
    let sources = files.iter().map(|(p, s)| (p.as_path(), s.as_str()));
    let mut candidates = rank_calls(
        &def,
        sources,
        &hit.words,
        hit.offset,
        hit.same_row,
        &hit.neighbors,
    );
    match candidates.len() {
        0 => Jump::Blocked,
        1 if complete => Jump::Exact(candidates.pop().unwrap()),
        _ => Jump::Choose(candidates),
    }
}

#[cfg(test)]
fn resolve_call<'a>(
    def: &'a Definition<'a>,
    files: impl Iterator<Item = (&'a Path, &'a str)>,
    nearby: &[String],
    glyph: usize,
    same_row: usize,
) -> Option<(PathBuf, u32, u32)> {
    let mut hits = rank_calls(def, files, nearby, glyph, same_row, &[None, None]);
    if hits.len() != 1 {
        return None;
    }
    let t = hits.pop()?;
    Some((t.path, t.line, t.col))
}
fn rank_calls<'a>(
    def: &'a Definition<'a>,
    files: impl Iterator<Item = (&'a Path, &'a str)>,
    nearby: &[String],
    glyph: usize,
    same_row: usize,
    neighbors: &[Option<String>; 2],
) -> Vec<Target> {
    let words: Vec<_> = nearby
        .iter()
        .take(24)
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    let Some(&clicked) = words.first() else {
        return vec![];
    };
    let number = clicked
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()));
    let clicked = number.unwrap_or(clicked);
    let mut wrappers = Vec::new();
    let mut calls = Vec::new();
    let sources = std::iter::once((def.file, def.raw)).chain(files);
    for (path, raw) in sources {
        let parsed;
        let tree = if path == def.file {
            &def.tree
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
                    if calls.len() + wrappers.len() >= LIMIT {
                        return vec![];
                    }
                    if let Some(owner) = owner {
                        wrappers.push((owner, callee));
                    } else {
                        let mut range = n.range();
                        range.start = n.children().next().unwrap().range().end;
                        calls.push((callee, path, raw, range));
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

    let mut winners = Vec::new();
    let mut top = None;
    let mut remaining = 16 * 1024 * 1024usize;
    for (callee, path, raw, range) in calls {
        if !names.contains(callee) {
            continue;
        }
        let start = range.start;
        let call = &raw[start..range.end];
        let Some(left) = remaining.checked_sub(call.len()) else {
            return Vec::new();
        };
        remaining = left;
        let score = |text: &str, limit: usize| {
            words.iter().take(limit).fold(0u32, |bits, s| {
                bits * 2 + u32::from(matches_value(text, s).next().is_some())
            })
        };
        let Some(value) = std::iter::once(clicked)
            .chain(words.iter().skip(1).copied())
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
        let mut rows = 0;
        for at in positions.by_ref().take(64) {
            let row_start = call[..at].rfind('\n').map_or(0, |n| n + 1);
            let row = call[row_start..].split('\n').next().unwrap_or_default();
            let relative = at - row_start;
            let mut support = 0;
            for (part, neighbor) in [
                (&row[..relative], &neighbors[0]),
                (&row[relative + value.len()..], &neighbors[1]),
            ] {
                if let Some(s) = neighbor
                    && matches_value(part, s).next().is_some()
                {
                    support += 1;
                }
            }
            let prefix = call[..at].trim();
            let numbered = number.is_some()
                && prefix == "("
                && call[at + value.len()..].trim_start().starts_with(',');
            let rank = (
                value == clicked,
                numbered,
                score(row, limit),
                support,
                context,
            );
            let inside = if value == clicked && number.is_none() {
                value.char_indices().nth(glyph).map_or(0, |(at, _)| at)
            } else {
                0
            };
            if top.is_none_or(|best| rank > best) {
                top = Some(rank);
                winners.clear();
            }
            if top == Some(rank) && winners.len() < 65 {
                winners.push((path, start + at + inside, raw));
            }
            rows += 1;
        }
        if rows == 64 && positions.next().is_some() {
            return vec![];
        }
    }
    if winners.len() > 64 {
        return vec![];
    }
    winners.sort_unstable_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    winners.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    winners
        .into_iter()
        .map(|(file, offset, raw)| target(file, raw, offset))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn open_root_does_not_probe_the_filesystem_or_an_unrelated_buffer() {
        let base = Path::new("virtual-worktree");
        let root = base.join("observations.typ");
        let hit = super::super::live_pages::delta::Click {
            words: vec!["83.5".into()],
            same_row: 1,
            ..Default::default()
        };
        let mut reads = 0;
        let jump = resolve_jump(base, &root, &root, 0, 0, &hit, |p| {
            assert_eq!(p, root);
            reads += 1;
            Some("#let f(x)=text(x)\n#f([83.5])".into())
        });
        assert_eq!(reads, 1);
        assert!(matches!(jump,Jump::Exact(t) if t.line==1 && t.col==4));
        let escape = base.join("../other.typ");
        assert!(matches!(
            resolve_jump(base, &root, &escape, 0, 0, &hit, |_| panic!(
                "unexpected snapshot"
            )),
            Jump::Original
        ));
    }

    #[test]
    fn closed_chapters_use_unsaved_edits_and_offer_equal_matches() {
        use super::super::live_pages::delta::Click;
        let dir = std::env::temp_dir().join(format!("zt-jump-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths = ["main.typ", "記号.typ", "章一.typ", "章二.typ"].map(|n| dir.join(n));
        let [root, lib, a, b] = &paths;
        std::fs::write(
            root,
            "#import \"記号.typ\": *\n#include \"章一.typ\"\n#include \"章二.typ\"",
        )
        .unwrap();
        std::fs::write(lib, "#let measurements(x)=table(columns:2,[角度],x)").unwrap();
        let row = "#measurements((\"🪐北|17.2\",))";
        std::fs::write(a, row).unwrap();
        std::fs::write(b, row).unwrap();
        let hit = Click {
            words: vec!["17.2".into(), "🪐北".into()],
            same_row: 2,
            offset: 2,
            ..Default::default()
        };
        let Jump::Choose(v) = resolve_jump(&dir, root, lib, 0, 22, &hit, |_| None) else {
            panic!("must show both chapters")
        };
        assert_eq!(v.len(), 2);
        assert!(v.iter().any(|t| t.path == *a) && v.iter().any(|t| t.path == *b));
        let Jump::Exact(t) = resolve_jump(&dir, root, lib, 0, 22, &hit, |p| {
            (p == b).then(|| row.replace("17.2", "42.6"))
        }) else {
            panic!("stale disk version")
        };
        assert_eq!(&t.path, a);
        assert_eq!(
            t.col,
            row[..row.find('.').unwrap()].encode_utf16().count() as u32
        );
        let partial = resolve_jump(&dir, root, lib, 0, 22, &hit, |p| {
            (p == root).then(|| "#include \"章一.typ\"\n#include file".into())
        });
        assert!(matches!(partial,Jump::Choose(v) if v.len()==1));
        for p in paths {
            std::fs::remove_file(p).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn equation_number_and_same_row_column_are_distinct() {
        let path = Path::new("example.typ");
        let equation = "#let eq = (i, body) => [#body (#i)]\n#eq(7, $7 + 7$)";
        let def = definition(path, equation, 0).unwrap();
        assert_eq!(
            best_call(&def, std::iter::empty(), &["(7)".into()], 1),
            Some((path.to_owned(), 1, 4))
        );
        let text = "#let tab(rows)=table(..rows)\n#tab(([2], [西], [2]))";
        let def = definition(path, text, 0).unwrap();
        let choices = rank_calls(
            &def,
            std::iter::empty(),
            &["2".into(), "西".into()],
            0,
            2,
            &[Some("西".into()), None],
        );
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].col, 17);
    }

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
    fn reverse_jump_into_wrapped_prose_does_not_cross_code() {
        let word = "夜空に見える星の明るさ";
        let intro = "🔭 観測地点の記録を済ませた後、";
        let line = format!("{intro}{word}を比べた。");
        assert_eq!(
            literal_column(&line, 0, 0, word, 4),
            Some(intro.encode_utf16().count() as u32 + 4)
        );
        assert_eq!(
            literal_column(&format!("#show: x\n#foo()[{line}]"), 1, 0, word, 4),
            None
        );
        assert_eq!(
            literal_column(&format!("{line}{line}"), 0, 0, word, 4),
            None
        );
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
    fn submission_checks_skip_examples() {
        let base = std::env::temp_dir().join(format!("vez-check-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let file = base.join("sample.typ");
        std::fs::write(&file,"// FIXME names\n#let todo(x) = x\n#todo[one]\n#highlight[two]\n#figure(rect())\n#figure(rect(),caption:[ok])\n`#figure(rect())`\n// #highlight[no]\n#figure(..opts)").unwrap();
        let idx = Index::build(&base, file.clone(), |_, _| Ok(None), false).unwrap();
        assert_eq!(
            idx.issues.iter().map(|(p, _)| p.row).collect::<Vec<_>>(),
            [0, 2, 3, 4]
        );
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(base).unwrap();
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
            |path, budget| {
                assert!(path == main || path == chapter);
                if path == chapter {
                    assert!(budget < 8 * 1024 * 1024);
                    return Ok(Some(changed.to_string()));
                }
                Ok(None)
            },
            false,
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
        assert_eq!(idx.issues.len(), 5, "{:?}", idx.issues);
        assert!(idx.issues.iter().any(|(_, s)| s.contains("<table>")));
        assert!(idx.issues.iter().any(|(_, s)| s.contains("@unknown")));
        std::fs::write(
            &main,
            "#include \"../private.typ\"\n#include file\n#bibliography(\"a.bib\")\n@doe",
        )
        .unwrap();
        let idx = Index::build(&base, main.clone(), |_, _| Ok(None), false).unwrap();
        assert!(idx.incomplete && idx.issues.is_empty());
        std::fs::remove_file(main).unwrap();
        std::fs::remove_file(chapter).unwrap();
        std::fs::remove_dir(base).unwrap();
    }
}

#[test]
fn unit_spacing_is_optional_and_excludes_math_code_and_comments() {
    let base = std::env::temp_dir().join(format!("vez-units-{}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    let path = base.join("unit.typ");
    std::fs::write(&path, "Text 11 kg and 4kg. 7 mm. $3mm$ `2mm` // 8mm").unwrap();
    for enabled in [false, true] {
        let found = Index::build(&base, path.clone(), |_, _| Ok(None), enabled).unwrap();
        assert_eq!(
            found
                .issues
                .iter()
                .filter(|i| i.1.starts_with("Check spacing"))
                .count(),
            enabled as usize
        );
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&base).unwrap();
}
