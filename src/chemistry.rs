// SPDX-License-Identifier: GPL-3.0-or-later
//! Keep chemistry documents portable. Both the picker and keyboard input
//! reference the same public package. No plugin lives in the editor process.
use anyhow::{Result, bail};
use typst_syntax::{LinkedNode, SyntaxKind, ast, parse};

const PACKAGE: &str = "@preview/typed-smiles:0.14.0";
const FUNCTIONS: &[&str] = &[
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
    JSON.get_or_init(|| {
        let mut data: serde_json::Value =
            serde_json::from_str(SNIPPETS).expect("chemistry snippets");
        for line in include_str!("chemical_names.tsv").lines() {
            let mut fields = line.split('\t');
            let (Some(smiles), Some(ja), Some(en)) = (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let prefixes: Vec<_> = [ja, en].into_iter().chain(fields).collect();
            data[format!("{en} ({ja})")] = serde_json::json!({
                "prefix": prefixes,
                "body": format!("smiles(\"{smiles}\")$0")
            });
        }
        data.to_string()
    })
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
        for (i, c) in rest.char_indices() {
            match c {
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
    for node in root.children() {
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
}
