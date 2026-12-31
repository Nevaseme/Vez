// SPDX-License-Identifier: GPL-3.0-or-later
//! Keep chemistry documents portable. Both the picker and keyboard input
//! reference the same public package. No plugin lives in the editor process.
use anyhow::{Result, bail};
use typst_syntax::{LinkedNode, SyntaxKind, ast, parse};

const PACKAGE: &str = "@preview/typed-smiles:0.14.0";
pub(super) const FUNCTIONS: &[&str] = &[
    "smiles",
    "mol-weight",
    "mol-formula",
    "reaction",
    "molecule-grid",
];

const SNIPPETS: &str = r#"{
    "Molecule (SMILES)": {"prefix":"smiles","body":"smiles(\"${1:CCO}\")$0"},
    "Molecular formula (SMILES)": {"prefix":"mol-formula","body":"mol-formula(\"${1:CCO}\")$0"},
    "Molecular weight (g/mol)": {"prefix":"mol-weight","body":"mol-weight(\"${1:CCO}\")$0"},
    "Reaction scheme": {"prefix":"reaction","body":"reaction(mol(\"${1:CCO}\"), rxn-arrow(), mol(\"${2:CC=O}\"))$0"},
    "Molecule grid": {"prefix":"molecule-grid","body":"molecule-grid(columns: 2, ..(\"${1:CCO}\", \"${2:CC=O}\").map(s => mol(s, label: [#mol-formula(s) · #calc.round(mol-weight(s), digits: 2) g/mol])))$0"}
}"#;

// Expand a name into a standard Typst expression at completion time. No
// dictionary lookup, translation or network request runs on each keystroke.
pub(super) fn snippets() -> &'static str {
    static JSON: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    JSON.get_or_init(|| build_snippets(include_str!("chemical_names.tsv")))
}
fn build_snippets(rows: &str) -> String {
    let mut data: serde_json::Value = serde_json::from_str(SNIPPETS).expect("chemistry snippets");
    for line in rows.lines() {
        let mut fields = line.split('\t');
        let (Some(smiles), Some(ja), Some(en)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let prefixes: Vec<_> = [ja, en].into_iter().chain(fields).collect();
        let base = format!("{en} ({ja})");
        let mut key = base.clone();
        let mut index = 1;
        while data.get(&key).is_some() {
            index += 1;
            key = format!("{base} [{index}]");
        }
        let literal = serde_json::Value::String(smiles.into())
            .to_string()
            .replace('\\', r"\\");
        data[key] = serde_json::json!({
            "prefix": prefixes, "description": smiles,
            "body": format!("smiles({literal})$0")
        });
    }
    data.to_string()
}

fn names(function: &str) -> &'static [&'static str] {
    match function {
        "smiles" => &["smiles"],
        "mol-formula" => &["mol-formula"],
        "mol-weight" => &["mol-weight"],
        "reaction" => &["reaction", "mol", "rxn-arrow"],
        "molecule-grid" => &["molecule-grid", "mol", "mol-formula", "mol-weight"],
        _ => &[],
    }
}

// Only inspect the text immediately surrounding the insertion point on
// ordinary input. Parsing is reserved for explicit chemistry expressions.
pub(super) fn candidate(prefix: &str) -> Option<(usize, &'static str)> {
    // A '#' in the argument can be a triple bond, e.g. C#N.
    for (start, _) in prefix.rmatch_indices('#') {
        let Some((name, rest)) = prefix[start + 1..].split_once('(') else {
            continue;
        };
        let Some(&name) = FUNCTIONS.iter().find(|&&s| s == name) else {
            continue;
        };
        if rest.contains('\n') {
            return None;
        }
        // A later opening parenthesis in normal prose must not trigger imports.
        let mut depth = 1;
        let mut quoted = false;
        let mut escaped = false;
        for (i, c) in rest.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            match c {
                '\\' if quoted => escaped = true,
                '"' => quoted = !quoted,
                '(' if !quoted => depth += 1,
                ')' if !quoted => {
                    depth -= 1;
                    if depth == 0 && i + 1 != rest.len() {
                        return None;
                    }
                }
                _ => (),
            }
        }
        return Some((start, name));
    }
    None
}

pub(super) fn import(
    source: &str,
    offset: usize,
    function: &str,
    automatic: bool,
) -> Result<String> {
    let required = names(function);
    if required.is_empty() {
        return Ok(String::new());
    }
    let tree = parse(source);
    let root = LinkedNode::new(&tree);
    if automatic
        && !root
            .children()
            .any(|node| node.kind() == SyntaxKind::FuncCall && node.range().start == offset + 1)
    {
        return Ok(String::new());
    }
    let mut needed = required.to_vec();
    let mut version = None;
    // Look down just the insertion path. Bindings in adjacent blocks do
    // not shadow the call, but parameters and earlier local imports do.
    let conflicts = |id: ast::Ident<'_>| required.contains(&id.get().as_str());
    let declarations = |node: &LinkedNode<'_>| {
        matches!(
            node.kind(),
            SyntaxKind::LetBinding | SyntaxKind::ModuleImport
        )
    };
    let mut visible: Vec<_> = root.children().filter(declarations).collect();
    let mut scope = root;
    while let Some(inner) = scope.children().find(|n| n.range().contains(&offset)) {
        if inner.cast::<ast::Closure>().is_some_and(|f| {
            f.params().children().any(|p| match p {
                ast::Param::Pos(p) => p.bindings().into_iter().any(conflicts),
                ast::Param::Named(p) => conflicts(p.name()),
                ast::Param::Spread(p) => p.sink_ident().is_some_and(conflicts),
            })
        }) || inner
            .cast::<ast::ForLoop>()
            .is_some_and(|f| f.pattern().bindings().into_iter().any(conflicts))
        {
            bail!(
                "A parameter or loop variable already uses a chemistry name. Rename it before inserting the structure."
            )
        }
        visible.extend(
            inner
                .children()
                .take_while(|n| n.range().end <= offset)
                .filter(declarations),
        );
        scope = inner;
    }
    for node in visible {
        if let Some(binding) = node.cast::<ast::LetBinding>()
            && binding
                .kind()
                .bindings()
                .iter()
                .any(|id| required.contains(&id.get().as_str()))
        {
            bail!(
                "A local definition already uses a chemistry name. Select a different name or import the package manually."
            )
        }
        let Some(import) = node.cast::<ast::ModuleImport>() else {
            continue;
        };
        let path = match import.source() {
            ast::Expr::Str(s) => s.get().to_string(),
            _ => String::new(),
        };
        let chemistry = path.starts_with("@preview/typed-smiles:");
        if chemistry {
            version = Some(path.clone());
        }
        let before = node.range().start < offset;
        match import.imports() {
            Some(ast::Imports::Wildcard) if chemistry && before => needed.clear(),
            Some(ast::Imports::Wildcard) if automatic => return Ok(String::new()),
            Some(ast::Imports::Items(items)) => {
                for item in items.iter() {
                    let id = item.bound_name();
                    let name = id.get().as_str();
                    if required.contains(&name) {
                        if !chemistry || !before || item.path().name().get() != id.get() {
                            bail!(
                                "Review the existing import of {name} before inserting this structure."
                            )
                        }
                        needed.retain(|x| *x != name);
                    }
                }
            }
            _ => {}
        }
    }
    if needed.is_empty() {
        return Ok(String::new());
    }
    if version.as_deref().is_some_and(|v| v != PACKAGE) {
        bail!("This document uses another typed-smiles version. Add the required imports manually.")
    }
    Ok(format!("#import \"{PACKAGE}\": {}\n", needed.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_smiles_snippets() {
        let data: serde_json::Value = serde_json::from_str(SNIPPETS).unwrap();
        let complete: serde_json::Value = serde_json::from_str(snippets()).unwrap();
        let ethanol = &complete["ethanol (エタノール)"];
        assert_eq!(ethanol["body"], "smiles(\"CCO\")$0");
        for name in ["エタノール", "ethanol"] {
            assert!(
                ethanol["prefix"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v == name)
            );
        }
        for snippet in complete
            .as_object()
            .unwrap()
            .values()
            .filter(|v| v["prefix"].is_array())
        {
            let text = format!(
                "#{}",
                snippet["body"].as_str().unwrap().trim_end_matches("$0")
            );
            assert_eq!(candidate(&text), Some((0, "smiles")));
            assert!(import(&text, 0, "smiles", true).unwrap().contains(PACKAGE));
        }
        for v in data.as_object().unwrap().values() {
            let name = v["prefix"].as_str().unwrap();
            let input = format!("結果 🧪 #{}(\"CCO\")", name);
            let (start, matched) = candidate(&input).unwrap();
            assert_eq!(matched, name);
            let change = import(&input, start, name, true).unwrap();
            assert!(change.starts_with(&format!("#import \"{PACKAGE}\": {name}")));
            let again = format!("{change}{input}");
            assert_eq!(
                import(&again, start + change.len(), name, true).unwrap(),
                ""
            );
        }
        assert!(candidate("#hello(").is_none());
        assert_eq!(candidate("#smiles(\"C#N\")"), Some((0, "smiles")));
        assert_eq!(candidate("#smiles(\"CCO\") continued ("), None);
        assert_ne!(import("#smiles(", 0, "smiles", true).unwrap(), "");
    }

    #[test]
    fn respect_local_scope() {
        for text in [
            "// #smiles()",
            "`#smiles()`",
            "/* #smiles() */",
            "\\#smiles()",
            "#let x = \"#smiles()\"",
            "#import \"mine.typ\": *\n#smiles()",
        ] {
            assert_eq!(
                import(text, text.find("#smiles").unwrap(), "smiles", true).unwrap(),
                ""
            );
        }
        for text in [
            "#let smiles(x) = x\n#smiles()",
            "#import \"mine.typ\": smiles\n#smiles()",
            "#import \"@preview/typed-smiles:0.10.0\": mol\n#smiles()",
        ] {
            assert!(import(text, text.find("#smiles").unwrap(), "smiles", true).is_err());
        }
        let text = format!("#import \"{PACKAGE}\": mol\n#reaction()");
        assert!(
            import(&text, text.find("#reaction").unwrap(), "reaction", true)
                .unwrap()
                .ends_with(": reaction, rxn-arrow\n")
        );
    }

    #[test]
    fn escaped_delimiters_do_not_import_from_later_prose() {
        assert_eq!(candidate(r#"#smiles("a\"b") text ("#), None);
        assert_eq!(candidate(r#"#smiles("a\\") ("#), None);
        assert_eq!(candidate(r#"#smiles("x\"(")"#), Some((0, "smiles")));
    }

    #[test]
    fn only_enclosing_bindings_shadow_the_call() {
        for text in [
            r#"#[#let smiles(s) = s
        #smiles("C")]"#,
            r#"#let draw(smiles) = [#smiles("C")]"#,
            r#"#for smiles in funcs [#smiles("C")]"#,
        ] {
            assert!(
                import(text, text.rfind("#smiles").unwrap(), "smiles", false).is_err(),
                "{text}"
            );
        }
        let text = "#[#let smiles(s) = s]\n#[#smiles(\"C\")]";
        assert!(
            import(text, text.rfind("#smiles").unwrap(), "smiles", false)
                .unwrap()
                .contains(PACKAGE)
        );
    }

    #[test]
    fn duplicate_names_keep_both_completions() {
        let json = build_snippets("C\t例\tsample\nCC\t例\tsample");
        let data: serde_json::Value = serde_json::from_str(&json).unwrap();
        let entries: Vec<_> = data
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, _)| k.starts_with("sample"))
            .collect();
        assert_eq!(entries.len(), 2);
        assert_ne!(entries[0].1["body"], entries[1].1["body"]);
    }
}
