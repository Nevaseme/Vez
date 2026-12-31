// SPDX-License-Identifier: GPL-3.0-or-later
//! Static facts from one Typst buffer. No file access or expression evaluation.
//! The caller resolves references against labels and bibliography keys across files.
use typst_syntax::{LinkedNode, SyntaxKind as K, ast, ast::AstNode as _};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: &'static str,
    pub value: String,
    /// UTF-8 byte offsets into the input, with an exclusive end.
    pub start: usize,
    pub end: usize,
    pub level: usize,
    pub conditional: bool,
}

fn inner(mut expr: ast::Expr<'_>) -> ast::Expr<'_> {
    while let ast::Expr::Parenthesized(group) = expr {
        expr = group.expr();
    }
    expr
}

pub(super) fn callee(call: ast::FuncCall<'_>) -> &str {
    match call.callee() {
        ast::Expr::Ident(id) => id.as_str(),
        ast::Expr::FieldAccess(access) if matches!(access.target(), ast::Expr::Ident(id) if id.as_str() == "std") => {
            access.field().as_str()
        }
        _ => "",
    }
}

// A spread argument can supply the first positional argument, so do not skip it.
fn positional(call: ast::FuncCall<'_>) -> impl Iterator<Item = Option<ast::Expr<'_>>> {
    call.args().items().filter_map(|arg| match arg {
        ast::Arg::Pos(expr) => Some(Some(inner(expr))),
        ast::Arg::Named(_) => None,
        ast::Arg::Spread(_) => Some(None),
    })
}

fn literal(expr: ast::Expr<'_>) -> Option<String> {
    match inner(expr) {
        ast::Expr::Str(s) => Some(s.get().into()),
        _ => None,
    }
}

fn label(call: ast::FuncCall<'_>) -> Option<String> {
    if callee(call) != "label" {
        return None;
    }
    let mut args = positional(call);
    let name = literal(args.next()??)?;
    args.next().is_none().then_some(name)
}

/// Collect candidates in source order. A dynamic target yields `unresolved` with
/// the operation name. Unknown functions are not assumed to access the project.
pub fn scan(text: &str) -> Vec<Item> {
    inspect(text).items
}

#[derive(Default)]
pub struct Scan {
    pub items: Vec<Item>,
    pub declarations: usize,
    pub styled: bool,
    pub fonts: std::collections::BTreeSet<String>,
    pub figures: std::collections::BTreeSet<usize>,
    // Optional, coalesced static text for submission limits. Keep this out of
    // normal lint/outline scans and their independent item budget.
    pub fragments: Vec<Item>,
    // Only capture paragraph boundaries and math when checking claims.
    pub paragraphs: Vec<usize>,
    pub wraps: Vec<std::ops::Range<usize>>,
    pub equations: Vec<std::ops::Range<usize>>,
}

fn primary_font(rule: ast::SetRule<'_>) -> Option<String> {
    if rule.condition().is_some()
        || !matches!(rule.target(),ast::Expr::Ident(id) if id.as_str()=="text")
    {
        return None;
    }
    let arg = rule.args().items().find_map(|arg| match arg {
        ast::Arg::Named(n) if n.name().as_str() == "font" => Some(inner(n.expr())),
        _ => None,
    })?;
    let font = match arg {
        ast::Expr::Array(list) => match list.items().next()? {
            ast::ArrayItem::Pos(expr) => literal(expr)?,
            _ => return None,
        },
        expr => literal(expr)?,
    };
    (!font.is_empty() && font.len() <= 256).then_some(font)
}

pub fn inspect(text: &str) -> Scan {
    with_checks(text, Default::default(), false)
}
pub fn with_checks(text: &str, checks: super::paper_lint::Checks, capture: bool) -> Scan {
    let mut result = Scan::default();
    let tree = typst_syntax::parse(text);
    let mut stack = vec![(LinkedNode::new(&tree), true, false)];
    let mut items = Vec::new();
    while let Some((node, visible, conditional)) = stack.pop() {
        let kind = node.kind();
        if visible
            && checks.active()
            && matches!(
                kind,
                K::LineComment | K::BlockComment | K::Text | K::FuncCall | K::Equation
            )
        {
            checks.visit(text, &node, &mut items);
        }
        if capture && visible && !conditional {
            match kind {
                K::Parbreak | K::Heading if result.paragraphs.len() <= 200_000 => {
                    result.paragraphs.push(node.offset());
                    if kind == K::Heading {
                        result.paragraphs.push(node.range().end)
                    }
                }
                K::Space if result.wraps.len() <= 200_000 => {
                    let gap = &text[node.range()];
                    if gap
                        .strip_prefix("\r\n")
                        .or_else(|| gap.strip_prefix('\n'))
                        .is_some_and(|tail| tail.bytes().all(|b| matches!(b, b' ' | b'\t')))
                    {
                        result.wraps.push(node.range());
                    }
                }
                K::Equation if result.equations.len() <= 200_000 => {
                    let math = &text[node.range()];
                    if !math.contains('#') && !math.contains("//") && !math.contains("/*") {
                        result.equations.push(node.range());
                    }
                }
                _ => {}
            }
        }
        if capture
            && visible
            && matches!(kind, K::Text | K::Str | K::Raw)
            && result.fragments.len() <= 200_000
        {
            let span = node.range();
            let tag = if kind == K::Text && !conditional {
                "prose"
            } else {
                "literal"
            };
            if tag == "prose"
                && let Some(last) = result.fragments.last_mut()
                && last.kind == tag
                && last.end <= span.start
                && text[last.end..span.start]
                    .chars()
                    .all(|c| c.is_whitespace() && !matches!(c, '\n' | '\r'))
            {
                last.end = span.end;
            } else {
                result.fragments.push(Item {
                    kind: tag,
                    value: String::new(),
                    start: span.start,
                    end: span.end,
                    level: 0,
                    conditional,
                });
            }
        }
        if kind == K::LineComment
            && visible
            && !conditional
            && super::research_inputs::stale(&text[node.offset()..])
        {
            items.push(Item {
                kind: "VEZ_STALE_RESEARCH_OUTPUT",
                value: "Research inputs changed. Recalculate the result.".into(),
                start: node.offset(),
                end: node.range().end,
                level: 0,
                conditional: false,
            });
        }
        if kind == K::Raw || kind.is_trivia() {
            continue;
        }
        if !node.get().children().as_slice().is_empty() {
            // Retain file dependencies even in dead branches: the PDF writer
            // must protect all declared inputs. Never evaluate user expressions.
            let dead = node.cast::<ast::Conditional>().and_then(|branch| {
                match inner(branch.condition()) {
                    ast::Expr::Bool(v) if v.get() => branch.else_body(),
                    ast::Expr::Bool(_) => Some(branch.if_body()),
                    _ => None,
                }
            });
            stack.extend(node.children().rev().map(|child| {
                let active = visible
                    && !dead.is_some_and(|expr| std::ptr::eq(expr.to_untyped(), child.get()));
                let uncertain = conditional
                    || matches!(kind, K::LetBinding | K::Closure | K::ForLoop | K::WhileLoop)
                    || (kind == K::Conditional
                        && !node
                            .cast::<ast::Conditional>()
                            .is_some_and(|v| matches!(inner(v.condition()), ast::Expr::Bool(_))));
                (child, active, uncertain)
            }));
        }
        let markup = node.parent().is_some_and(|p| p.kind() == K::Markup);
        let mut start = node.offset();
        let end = node.range().end;
        if matches!(kind, K::ModuleImport | K::ModuleInclude | K::FuncCall)
            && text[..start].ends_with('#')
        {
            start -= 1;
        }
        let mut add = |kind, value: String, level| {
            items.push(Item {
                kind,
                value,
                start,
                end,
                level,
                conditional,
            });
        };
        match kind {
            // Runtime evaluation can hide imports even in literal strings.
            // Account for direct calls, std.eval and assigning eval to an alias.
            K::Ident if &text[start..end] == "eval" => add("unresolved", "eval".into(), 0),
            K::SetRule => {
                if visible
                    && !conditional
                    && node.parent().is_some_and(|p| p.parent().is_none())
                    && let Some(name) = node.cast::<ast::SetRule>().and_then(primary_font)
                {
                    result.fonts.insert(name);
                }
                result.styled |= node
                    .children()
                    .any(|v| v.leaf_text().as_str() == "bibliography");
            }
            K::Heading if visible => {
                if let Some(heading) = node.cast::<ast::Heading>() {
                    let title = text[start..end].trim_start_matches('=').trim();
                    add("heading", title.into(), heading.depth().get());
                }
            }
            K::RefMarker if visible => {
                // Typst tokenizes the domain in an unescaped email as a reference.
                let prev = text[..start].chars().next_back();
                if !prev.is_some_and(|c| c.is_ascii_alphanumeric() || "_+.-".contains(c)) {
                    add("ref", text[start + 1..end].into(), 0);
                }
            }
            K::Label if visible && markup => {
                if let Some(id) = node.cast::<ast::Label>() {
                    if !conditional
                        && node.prev_sibling().is_some_and(|prev| {
                            prev.cast::<ast::FuncCall>()
                                .is_some_and(|call| matches!(callee(call), "figure" | "table"))
                        })
                    {
                        result.figures.insert(start);
                    }
                    add("label", id.get().into(), 0);
                }
            }
            K::ModuleImport | K::ModuleInclude => {
                let (op, source) = if let Some(module) = node.cast::<ast::ModuleImport>() {
                    ("import", literal(module.source()))
                } else {
                    (
                        "include",
                        node.cast::<ast::ModuleInclude>()
                            .and_then(|i| literal(i.source())),
                    )
                };
                match source {
                    Some(path) if path.starts_with('@') => add("package", path, 0),
                    Some(path) => add(op, path, 0),
                    None => add("unresolved", op.into(), 0),
                }
            }
            K::FuncCall => {
                let Some(call) = node.cast::<ast::FuncCall>() else {
                    continue;
                };
                let name = callee(call);
                let mut args = positional(call);
                let mut emit = |kind, value: Option<String>| match value {
                    Some(v) if !v.is_empty() => add(kind, v, 0),
                    _ => add("unresolved", name.into(), 0),
                };
                match name {
                    "cite" | "ref" if visible => emit(
                        if name == "cite" { "cite" } else { "ref" },
                        match args.next().flatten() {
                            Some(ast::Expr::Label(id)) => Some(id.get().into()),
                            Some(ast::Expr::FuncCall(f)) => label(f),
                            _ => None,
                        },
                    ),
                    "label" if visible && markup => emit("label", label(call)),
                    "bibliography" => {
                        result.declarations += 1;
                        let mut args = args.peekable();
                        if args.peek().is_none() {
                            emit("bibliography", None);
                        }
                        for arg in args {
                            if let Some(ast::Expr::Array(paths)) = arg {
                                for path in paths.items() {
                                    emit(
                                        "bibliography",
                                        match path {
                                            ast::ArrayItem::Pos(s) => literal(s),
                                            ast::ArrayItem::Spread(_) => None,
                                        },
                                    );
                                }
                            } else {
                                emit("bibliography", arg.and_then(literal));
                            }
                        }
                    }
                    "image" | "read" | "csv" | "json" | "toml" | "yaml" | "xml" | "cbor"
                    | "plugin" => emit("asset", args.next().flatten().and_then(literal)),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    result.items = items;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(text: &str, expected: &[(&str, &str)]) {
        let items = scan(text);
        assert_eq!(
            items
                .iter()
                .map(|i| (i.kind, i.value.as_str()))
                .collect::<Vec<_>>(),
            expected
        );
        assert!(items.windows(2).all(|p| p[0].start <= p[1].start));
        for i in items {
            assert!(!text[i.start..i.end].is_empty());
            assert_eq!(i.level > 0, i.kind == "heading");
        }
    }

    #[test]
    fn markup_and_citations_preserve_byte_ranges() {
        let text = "= 研究 🧪 <intro>\r\n== 手法\r\n参照@intro[補足 @work] #cite( <paper>, form: \"year\") #cite( label( \"a/b\" ) )";
        check(
            text,
            &[
                ("heading", "研究 🧪"),
                ("label", "intro"),
                ("heading", "手法"),
                ("ref", "intro"),
                ("ref", "work"),
                ("cite", "paper"),
                ("cite", "a/b"),
            ],
        );
        let items = scan(text);
        assert_eq!((items[0].level, items[2].level), (1, 2));
        assert_eq!(&text[items[3].start..items[3].end], "@intro");
        assert_eq!(
            &text[items[6].start..items[6].end],
            "#cite( label( \"a/b\" ) )"
        );
    }

    #[test]
    fn ignores_inert_markup_and_label_arguments() {
        check(
            r##"// @comment
/* #cite(<bad>) /* #image("skip") */ */
`@raw #cite(<raw>)`
```typ
= Code
#include "skip"
```
#let key = <value>
#let text = "@something"
\@escaped somebody+tag@domain.example
#cite(key) #cite(label(key)) #label("a/b") @real"##,
            &[
                ("unresolved", "cite"),
                ("unresolved", "cite"),
                ("label", "a/b"),
                ("ref", "real"),
            ],
        );
    }

    #[test]
    fn literal_conditionals_keep_dependencies_but_hide_unreachable_markup() {
        check(
            r#"#if false [
= Hidden <hidden>
#cite(label("unused" + "/extra")) @hidden
#include "protected.typ"
] else [@kept]
#if (true) [@shown] else [#cite(key)]
#if flag [#cite(key)] else [@possible]"#,
            &[
                ("include", "protected.typ"),
                ("ref", "kept"),
                ("ref", "shown"),
                ("unresolved", "cite"),
                ("ref", "possible"),
            ],
        );
    }

    #[test]
    fn dependencies_are_static_only_and_keep_source_order() {
        check(
            r#"#include "章/one.typ"
#import "local.typ": thing
#import "@preview:example:1.0.0": *
#bibliography(("refs.bib", "refs.yaml", other), style: "ieee")
#bibliography("two.bib", "three.bib")
#let data = csv("values.csv")
#image(width: 5cm, "graph.svg")
#std.read("raw.txt")
#include path
#import module: *
#bibliography(db)
#image(file)
#reader.image("unrelated.png")"#,
            &[
                ("include", "章/one.typ"),
                ("import", "local.typ"),
                ("package", "@preview:example:1.0.0"),
                ("bibliography", "refs.bib"),
                ("bibliography", "refs.yaml"),
                ("unresolved", "bibliography"),
                ("bibliography", "two.bib"),
                ("bibliography", "three.bib"),
                ("asset", "values.csv"),
                ("asset", "graph.svg"),
                ("asset", "raw.txt"),
                ("unresolved", "include"),
                ("unresolved", "import"),
                ("unresolved", "bibliography"),
                ("unresolved", "image"),
            ],
        );
    }
}
