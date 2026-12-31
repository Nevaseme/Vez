// SPDX-License-Identifier: GPL-3.0-or-later
//! Legacy CLI result shapes over the same source snapshot as the editor.
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{
    collections::BTreeSet,
    fs::File,
    io::Read as _,
    path::{Path, PathBuf},
};

pub(crate) fn filename(path: &Path) -> Result<String> {
    let name = path.to_str().context("Invalid filename")?;
    // Rust's canonicalize adds the Win32 extended-length prefix. The existing
    // JSON interface returns ordinary absolute paths with native separators.
    #[cfg(windows)]
    let name = name
        .strip_prefix(r"\\?\")
        .unwrap_or(name)
        .replace('/', "\\");
    Ok(name.to_owned())
}

// Find a record or field boundary outside nested braces and quoted strings.
fn boundary(text: &str, delimiter: u8) -> Option<usize> {
    let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
    for (i, b) in text.bytes().take(524289).enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match b {
            b'\\' => escaped = true,
            b'"' if depth == 0 => quoted = !quoted,
            _ if quoted => {}
            b'{' => depth += 1,
            b'}' if depth > 0 => depth -= 1,
            b if depth == 0 && b == delimiter => return Some(i),
            _ => {}
        }
    }
    None
}

fn title(mut fields: &str) -> String {
    while !fields.is_empty() {
        let end = boundary(fields, b',').unwrap_or(fields.len());
        let field = &fields[..end];
        fields = fields.get(end + 1..).unwrap_or_default();
        if let Some((key, value)) = field.split_once('=')
            && key.trim().eq_ignore_ascii_case("title")
        {
            return value
                .trim()
                .trim_matches('"')
                .replace(['{', '}'], " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
        }
    }
    String::new()
}

fn entries(mut text: &str, mut emit: impl FnMut(&str, &str) -> Result<()>) -> Result<()> {
    while !text.is_empty() {
        text = text.trim_start();
        if let Some(record) = text.strip_prefix('@') {
            let rest = record.trim_start_matches(|c: char| c.is_ascii_alphabetic());
            let kind = &record[..record.len() - rest.len()];
            let rest = rest.trim_start();
            if !kind.is_empty() && rest.starts_with(['{', '(']) {
                let close = if rest.starts_with('{') { b'}' } else { b')' };
                let body = &rest[1..];
                let end = boundary(body, close).context("Incomplete or oversized BibTeX entry")?;
                text = &body[end + 1..];
                if !matches!(
                    kind.to_ascii_lowercase().as_str(),
                    "comment" | "string" | "preamble"
                ) && let Some((key, fields)) = body[..end].split_once(',')
                {
                    let key = key.trim();
                    if !key.is_empty()
                        && key.len() <= 512
                        && !key
                            .chars()
                            .any(|c| c.is_whitespace() || c.is_control() || "{}()".contains(c))
                    {
                        emit(key, fields)?;
                    }
                }
                continue;
            }
        }
        text = text.split_once('\n').map_or("", |(_, tail)| tail);
    }
    Ok(())
}

fn bibliography_paths(root: &Path, report: &Value, bib: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut paths = bib.to_vec();
    if paths.is_empty() {
        for item in report["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .chain(report["unresolved"].as_array().unwrap())
        {
            ensure!(
                item["kind"] != "bibliography",
                "Expected a readable .bib bibliography. Use --bib FILE."
            );
        }
        for (path, entry) in report["files"].as_object().unwrap() {
            if entry["kind"] == "bibliography" {
                paths.push(root.join(path));
            }
        }
    }
    ensure!(
        !paths.is_empty(),
        "No literal BibTeX bibliography found. Use --bib FILE."
    );
    for path in &mut paths {
        ensure!(
            path.extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("bib"))
                && vez_core::plain(root, path)
                && path.is_file(),
            "Expected a regular .bib file inside the project"
        );
        *path = path.canonicalize()?;
    }
    paths.sort_by_cached_key(|path| (path.to_string_lossy().to_lowercase(), path.clone()));
    paths.dedup();
    Ok(paths)
}

pub fn run(
    command: &str,
    root: &Path,
    main: &Path,
    bib: &[PathBuf],
    unused: bool,
) -> Result<Value> {
    ensure!(
        matches!(command, "refs" | "outline"),
        "Unknown source command"
    );
    let report = vez_core::check(root, main, &json!({}), &Default::default(), None)?;
    if command == "outline" {
        let mut headings = Vec::new();
        for item in report["headings"].as_array().unwrap() {
            let path = root.join(item["path"].as_str().context("Missing heading source")?);
            headings.push(json!({"file":filename(&path)?,"line":item["line"],
                "level":item["level"],"title":item["value"]}));
        }
        return Ok(json!({"headings":headings}));
    }
    let cited: BTreeSet<_> = report["citations"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["value"].as_str())
        .collect();
    // A computed key or an unreadable module can reference any remaining key.
    // Leave those entries unknown and exclude them from --unused.
    let unknown = report["unresolved"]
        .as_array()
        .unwrap()
        .iter()
        .chain(report["diagnostics"].as_array().unwrap())
        .any(|item| {
            matches!(
                item["kind"].as_str(),
                Some("package" | "include" | "import")
            ) || (item["kind"] == "unresolved"
                && matches!(item["value"].as_str(), Some("cite" | "include" | "import")))
        });
    let mut result = Vec::new();
    let mut remaining = 32 << 20;
    let canonical = root.canonicalize()?;
    for path in bibliography_paths(root, &report, bib)? {
        let relative = path
            .strip_prefix(&canonical)?
            .to_str()
            .context("Invalid bibliography path")?
            .replace('\\', "/");
        let file = filename(&path)?;
        let mut bytes = Vec::new();
        File::open(&path)?
            .take(remaining as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= remaining, "Bibliographies exceed 32 MiB");
        remaining -= bytes.len();
        if let Some(sha) = report["files"][&relative]["sha256"].as_str() {
            ensure!(
                format!("{:x}", Sha256::digest(&bytes)) == sha,
                "Bibliography changed during inspection"
            );
        }
        let text = std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))?;
        entries(text, |key, fields| {
            let used = if cited.contains(key) {
                Some(true)
            } else {
                (!unknown).then_some(false)
            };
            if !unused || used == Some(false) {
                ensure!(result.len() < 50000, "Too many bibliography entries");
                result.push(json!({"file":file,"key":key,"title":title(fields),"used":used}));
            }
            Ok(())
        })?;
    }
    Ok(json!({"entries":result}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn source_order_and_literal_citations_match_the_installed_cli() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let main = root.join("a & b.typ");
        let chapter = root.join("章 1.typ");
        let bib = root.join("refs.bib");
        fs::write(
            &main,
            "= Example\n#include \"章 1.typ\"\n= End\n#include \"章 1.typ\"\n#bibliography(\"refs.bib\")",
        )?;
        fs::write(
            &chapter,
            concat!(
                "== Results\r\nSee @test. #cite(label(\"a/b\"))\n",
                "#cite( label( \"hidden/key\" ), form: none)\n",
                "\\#cite(label(\"unused\"))\n#if false [#cite(label(\"unused\" + \"/extra\"))]\n",
                "// @unused #cite(label(\"unused\"))\n\x60@unused\x60\n",
                "/*\n== Hidden\n*/\n<local> @local"
            ),
        )?;
        fs::write(
            &bib,
            concat!(
                "\u{feff}@book{test, title={Vez}, author={Example}}\n",
                "@book{a/b, title={Literal}}\n@book{hidden/key, title={Silent}}\n",
                "@article{unused, title={Unused}}\n@book{local, title={Local}}"
            ),
        )?;
        let headings = run("outline", root, &main, &[], false)?;
        assert_eq!(
            headings["headings"][1],
            json!({
                "title":"Results", "file":filename(&chapter)?, "line":1, "level":2
            })
        );
        assert_eq!(headings["headings"][2]["title"], "End");
        assert_eq!(headings["headings"].as_array().unwrap().len(), 3);
        let refs = run("refs", root, &main, &[], false)?;
        let rows = refs["entries"].as_array().unwrap();
        assert_eq!(
            rows.iter().map(|row| &row["used"]).collect::<Vec<_>>(),
            [true, true, true, false, false]
        );
        fs::write(
            &main,
            "#read(\"refs.bib\")\n#include \"章 1.typ\"\n#bibliography(\"refs.bib\")",
        )?;
        assert_eq!(run("refs", root, &main, &[], false)?, refs);
        let unused = run("refs", root, &main, &[bib.clone(), bib], true)?;
        assert_eq!(unused["entries"], json!([rows[3], rows[4]]));
        Ok(())
    }

    #[test]
    fn dynamic_keys_and_unresolved_modules_are_not_proof_of_non_use() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let main = root.join("main.typ");
        fs::write(
            root.join("refs.bib"),
            "@book{used,title={A}}\n@book{maybe,title={B}}",
        )?;
        for expr in [
            "#cite(key)",
            "#cite(label(key))",
            "#include path",
            "#include \"missing.typ\"",
        ] {
            fs::write(
                &main,
                format!("#bibliography(\"refs.bib\")\n#cite(<used>) {expr}"),
            )?;
            let refs = run("refs", root, &main, &[], false)?;
            assert_eq!(refs["entries"][0]["used"], true);
            assert!(refs["entries"][1]["used"].is_null());
            assert_eq!(run("refs", root, &main, &[], true)?["entries"], json!([]));
        }
        Ok(())
    }

    #[test]
    fn explicit_bibliographies_override_detection_and_stay_local() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("project");
        fs::create_dir(&root)?;
        let main = root.join("main.typ");
        fs::write(&main, "#bibliography(\"missing.bib\")")?;
        let a = root.join("A.bib");
        let b = root.join("b.bib");
        fs::write(
            &a,
            concat!(
                "% @book{fake,title={Fake}}\n@comment{ignore\n@book{nested,title={No}}}\n",
                "@STRING{short=\"Hello\"}\n@book(key, author=\"A, B\", TiTLE={A {nested}, title})"
            ),
        )?;
        fs::write(&b, "@article{two,title=\"A, B\"}")?;
        assert!(run("refs", &root, &main, &[], false).is_err());
        let output = run("refs", &root, &main, &[b, a], false)?;
        assert_eq!(output["entries"].as_array().unwrap().len(), 2);
        assert_eq!(output["entries"][0]["title"], "A nested , title");
        assert_eq!(output["entries"][1]["title"], "A, B");
        let outside = tmp.path().join("outside.bib");
        fs::write(&outside, "@book{outside,title={A}}")?;
        assert!(run("refs", &root, &main, &[outside], false).is_err());
        Ok(())
    }
}
