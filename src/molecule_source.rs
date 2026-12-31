// SPDX-License-Identifier: GPL-3.0-or-later
//! Round-trip only Vez's generated Typst calls. A figure supplied by the
//! manuscript is never rendered or executed while recovering the input.
use super::{chemistry, compiler, preview_platform, preview_root, research};
use anyhow::{Context as _, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use sha2::{Digest, Sha256};
use std::{
    fs,
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};
use typst_syntax::{LinkedNode, SyntaxKind, parse};

const TAG: &str = "<!-- Vez SMILES ";
const MAX_SVG: u64 = 16 << 20;
#[derive(Debug)]
pub struct Existing {
    pub range: Range<usize>,
    pub function: &'static str,
    pub input: String,
    pub style: &'static str,
    pub color: bool,
    pub svg: bool,
}

fn strings(mut s: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    while let Some((_, tail)) = s.split_once('"') {
        let (value, rest) = tail.split_once('"')?;
        if value.len() > 1024 || out.len() > 16 {
            return None;
        }
        out.push(value.replace(r"\\", r"\"));
        s = rest;
    }
    Some(out)
}

fn decode(s: &str, range: Range<usize>, svg: bool) -> Option<Existing> {
    if s.len() > 32768 {
        return None;
    }
    let function = chemistry::FUNCTIONS
        .iter()
        .copied()
        .find(|name| s.starts_with(&format!("#{name}(")))?;
    let mut style = "";
    let mut color = false;
    let input = match function {
        "reaction" => {
            let arrow = if s.contains("kind: \"equilibrium\"") {
                style = "equilibrium";
                "rxn-arrow(kind: \"equilibrium\")"
            } else {
                "rxn-arrow()"
            };
            let (a, b) = s.split_once(arrow)?;
            format!("{}>>{}", strings(a)?.join("."), strings(b)?.join("."))
        }
        "molecule-grid" => strings(s)?.join("\n"),
        _ => {
            color = s.contains("color: true");
            style = ["acs", "nature", "rsc", "wiley"]
                .into_iter()
                .find(|name| s.contains(&format!("style: \"{name}\"")))
                .unwrap_or("");
            strings(s)?.into_iter().next()?
        }
    };
    let alias = matches!(function, "smiles" | "mol-formula" | "mol-weight")
        && (research::names(&input).is_some()
            || matches!(
                input.as_str(),
                "xylene" | "propanol" | "キシレン" | "プロパノール"
            ))
        && s == format!("#{function}({})", serde_json::to_string(&input).ok()?);
    if !alias && research::molecule(function, &input, style, color).ok()? != s {
        return None;
    }
    Some(Existing {
        range,
        function,
        input,
        style,
        color,
        svg,
    })
}

fn recover(call: &str, root: &Path, file: &Path, dirty: &[PathBuf]) -> Option<String> {
    let literal = call.strip_prefix("#image(")?.strip_suffix(')')?;
    let raw: String = serde_json::from_str(literal).ok()?;
    if serde_json::to_string(&raw).ok()? != literal {
        return None;
    }
    let path = preview_root::target(root, file.parent()?, &raw)?;
    let name = path.file_name()?.to_str()?;
    if !name.starts_with("structure-")
        || !name.ends_with(".svg")
        || !preview_root::plain(root, &path)
        || dirty.iter().any(|p| {
            p == &path || cfg!(windows) && p.as_os_str().eq_ignore_ascii_case(path.as_os_str())
        })
        || !path.is_file()
        || path.metadata().ok()?.len() > MAX_SVG
    {
        return None;
    }
    let svg = fs::read_to_string(&path).ok()?;
    if name
        != format!(
            "structure-{:.20}.svg",
            format!("{:x}", Sha256::digest(svg.as_bytes()))
        )
    {
        return None;
    }
    let (_, data) = svg.rsplit_once(TAG)?;
    let encoded = data.strip_suffix(" -->\n")?;
    if encoded.len() > 44_000 {
        return None;
    }
    String::from_utf8(B64.decode(encoded).ok()?).ok()
}

pub fn at(
    text: &str,
    selection: Range<usize>,
    root: &Path,
    file: &Path,
    dirty: &[PathBuf],
) -> Result<Option<Existing>> {
    let original = text.get(selection.clone()).context("Invalid selection")?;
    let selection = if !original.trim().is_empty() {
        let start = selection.start + original.len() - original.trim_start().len();
        start..start + original.trim().len()
    } else {
        selection
    };
    if !text.contains('#') {
        return Ok(None);
    }
    ensure!(text.len() <= 96 * 1024, "Select a single structure.");
    let tree = parse(text);
    let mut node = LinkedNode::new(&tree);
    loop {
        if node.kind() == SyntaxKind::FuncCall {
            let range = node.range().start.saturating_sub(1)..node.range().end;
            let call = &text[range.clone()];
            let image = call.starts_with("#image(");
            if range.start <= selection.start
                && selection.end <= range.end
                && (image
                    || chemistry::FUNCTIONS
                        .iter()
                        .any(|name| call.starts_with(&format!("#{name}("))))
            {
                let model = if image {
                    recover(call, root, file, dirty).and_then(|s| decode(&s, range.clone(), true))
                } else {
                    decode(call, range.clone(), false)
                };
                if model.is_none() && range.end == selection.start {
                    return Ok(None);
                }
                ensure!(
                    model.is_some(),
                    "Custom or incomplete expression. Edit it in the source."
                );
                return Ok(model);
            }
        }
        let Some(child) = node.children().find(|child| {
            let r = child.range();
            child.kind() != SyntaxKind::Hash
                && r.start
                    .saturating_sub(usize::from(child.kind() == SyntaxKind::FuncCall))
                    <= selection.start
                && selection.end <= r.end
                && (selection.start < r.end || child.kind() == SyntaxKind::FuncCall)
        }) else {
            break;
        };
        node = child;
    }
    Ok(None)
}

pub fn tagged(svg: &str, code: &str) -> Result<String> {
    ensure!(
        svg.contains("<svg") && svg.contains("</svg>") && !svg.contains(TAG),
        "Invalid structure"
    );
    Ok(format!("{svg}\n{TAG}{} -->\n", B64.encode(code)))
}

pub async fn render(code: &str) -> Result<String> {
    // Rebuild input only from the bounded generator. Never compile arbitrary
    // Typst supplied in the manuscript, existing SVG or clipboard.
    let molecule = decode(code, 0..code.len(), false).context("Unsupported structure")?;
    let generated = research::molecule(
        molecule.function,
        &molecule.input,
        molecule.style,
        molecule.color,
    )?;
    let imports = chemistry::import("", 0, molecule.function, false)?;
    let temp = tempfile::tempdir()?;
    let diagram = temp.path().join("diagram.typ");
    let svg = temp.path().join("diagram.svg");
    fs::write(
        &diagram,
        format!(
            "{imports}#set page(width: auto, height: auto, margin: 4pt, fill: none)\n{generated}\n"
        ),
    )?;
    let mut child = compiler::command(&preview_platform::tinymist()?)
        .current_dir(temp.path())
        .args(["compile", "--root", ".", "diagram.typ", "diagram.svg"])
        .stdout(std::process::Stdio::null())
        .spawn()?;
    let errors = child.stderr.take().context("Missing compiler output")?;
    smol::future::or(
        async {
            let message = compiler::read_limited(errors, 128 << 10).await?;
            ensure!(
                child.status().await?.success(),
                "{}",
                String::from_utf8_lossy(&message)
                    .lines()
                    .find(|s| s.contains("error:"))
                    .unwrap_or("Check the SMILES and typed-smiles package.")
            );
            ensure!(
                svg.is_file() && svg.metadata()?.len() <= MAX_SVG,
                "Diagram too large."
            );
            Ok(fs::read_to_string(&svg)?)
        },
        async {
            smol::Timer::after(Duration::from_secs(30)).await;
            anyhow::bail!("Diagram timed out")
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generated_calls_keep_scientific_input_and_options() -> Result<()> {
        let root = tempfile::tempdir()?;
        let file = root.path().join("a.typ");
        for (kind, input, style, color) in [
            ("smiles", r"C/C=C\C", "acs", true),
            ("mol-formula", "C#N", "", false),
            ("mol-weight", "酢酸", "", false),
            ("reaction", "塩化ナトリウム>>Na.Cl", "equilibrium", false),
            ("molecule-grid", "CCO\nCC=O", "", false),
        ] {
            let code = research::molecule(kind, input, style, color)?;
            let source = format!("図🧪 {code} 後");
            let base = source.find('#').unwrap();
            let full = format!("  {code}\n");
            let hit = at(&full, 0..full.len(), root.path(), &file, &[])?.context("line")?;
            assert_eq!(&full[hit.range], code);
            for range in [base..base + code.len(), base + 5..base + 5, base..base] {
                let hit =
                    at(&source, range, root.path(), &file, &[])?.with_context(|| code.clone())?;
                assert_eq!(hit.range, base..base + code.len());
                assert_eq!(
                    research::molecule(hit.function, &hit.input, hit.style, hit.color)?,
                    code
                );
            }
            let svg = tagged("<svg></svg>", &code)?;
            let call =
                research::save_figure(root.path(), &file, "img", false, &svg, "structure", &[])?;
            let hit =
                at(&call, 0..call.len(), root.path(), &file, &[])?.context("Lost SVG metadata")?;
            assert!(hit.svg);
            let path = root
                .path()
                .join(serde_json::from_str::<String>(&call[7..call.len() - 1])?);
            assert!(
                at(
                    &call,
                    0..call.len(),
                    root.path(),
                    &file,
                    std::slice::from_ref(&path)
                )
                .is_err()
            );
            fs::write(path, format!("edited {svg}"))?;
            assert!(at(&call, 0..call.len(), root.path(), &file, &[]).is_err());
        }
        Ok(())
    }
    #[test]
    fn protect_custom_options_code_and_prose() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let lookup = |s: &str, i| at(s, i..i, dir.path(), &dir.path().join("draft.typ"), &[]);
        assert!(lookup(r#"#smiles("CCO",scale: 2)"#, 7).is_err());
        assert!(lookup(r#"#smiles("CCO""#, 8).is_err());
        assert!(lookup(r#"// #smiles("CCO")"#, 10)?.is_none());
        assert!(lookup(r#"#image("../../structure-00000000000000000000.svg")"#, 8).is_err());
        assert!(lookup(r#"#reaction(mol("CCO"), evaluate())"#, 10).is_err());
        assert!(lookup(r#"#mol-weight("酢酸")"#, 7)?.is_some());
        Ok(())
    }
}
