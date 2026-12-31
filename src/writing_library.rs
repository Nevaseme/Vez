// SPDX-License-Identifier: GPL-3.0-or-later
//! Local references. Index only requested chapters, never an entire workspace.
use super::{preview_root, writing_files};
use anyhow::{Context as _, Result, ensure};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::LazyLock,
};
use typst_syntax::{LinkedNode, SyntaxKind as K, ast};

#[derive(Clone, Debug)]
pub struct Entry {
    pub key: String,
    pub title: String,
    pub author: String,
    pub year: String,
    pub doi: String,
    raw: String,
}
impl Entry {
    pub fn display(&self) -> String {
        format!(
            "{}   {}   {}  {}  {}",
            self.key, self.title, self.author, self.year, self.doi
        )
    }
}

pub fn doi(text: &str) -> Option<String> {
    static ID: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^(?:https?://(?:dx\.)?doi\.org/|doi:\s*)?(10\.\d{4,9}/[-a-z0-9._;()/+:]+)$",
        )
        .unwrap()
    });
    let value = text.trim().trim_end_matches(['.', ',']);
    if value.len() > 512 {
        return None;
    }
    let id = ID.captures(value)?.get(1)?.as_str();
    (!id.split('/').any(|s| matches!(s, "" | "." | ".."))).then(|| id.to_ascii_lowercase())
}

// Scan each complete record once. Quoted braces, nested fields and escaped
// quotes must not terminate a BibTeX entry or expose a pseudo-entry inside it.
fn field_end(text: &str, mut depth: usize, paren: bool, field: bool) -> Option<usize> {
    let mut quoted = false;
    let mut escape = false;
    for (i, c) in text.char_indices() {
        if i > 524288 {
            return None;
        }
        if escape {
            escape = false;
            continue;
        }
        match c {
            '\\' => escape = true,
            '"' if depth == 1 => quoted = !quoted,
            _ if quoted => {}
            '{' => depth += 1,
            '}' if depth > 1 => depth -= 1,
            '}' if !paren => return Some(i),
            ')' if depth == 1 && paren => return Some(i),
            ',' if field && depth == 1 => return Some(i),
            _ => {}
        }
    }
    None
}
pub fn parse(text: &str) -> Result<Vec<Entry>> {
    static START: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?im)^[ \t]*@([a-z]+)\s*([({])").unwrap());
    let mut out = vec![];
    let mut tail = text;
    while let Some(h) = START.captures(tail) {
        let body = &tail[h[0].len() + h.get(0).unwrap().start()..];
        let end = field_end(body, 1, &h[2] == "(", false)
            .context("Incomplete or oversized BibTeX entry.")?;
        let data = &body[..end];
        tail = &body[end + 1..];
        if matches!(
            h[1].to_ascii_lowercase().as_str(),
            "comment" | "preamble" | "string"
        ) {
            continue;
        }
        let Some((key, mut fields)) = data.split_once(',') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty()
            || key.len() > 512
            || key
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || "{}()".contains(c))
        {
            continue;
        }
        ensure!(out.len() < 20000, "Bibliography exceeds 20,000 entries.");
        let mut item = Entry {
            key: key.into(),
            title: String::new(),
            author: String::new(),
            year: String::new(),
            doi: String::new(),
            raw: format!("@{}{{", &h[1]),
        };
        while !fields.is_empty() {
            let i = field_end(fields, 1, false, true).unwrap_or(fields.len());
            let pair = fields[..i].trim();
            fields = fields.get(i + 1..).unwrap_or("");
            let Some((name, val)) = pair.split_once('=') else {
                continue;
            };
            let name = name.trim().to_ascii_lowercase();
            if matches!(name.as_str(), "file" | "local-url") {
                continue;
            }
            item.raw.push_str(",\n  ");
            item.raw.push_str(pair);
            if !matches!(name.as_str(), "title" | "author" | "year" | "doi") {
                continue;
            }
            let value = val
                .trim()
                .trim_matches('"')
                .replace(['{', '}'], "")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            match name.as_str() {
                "title" => item.title = value,
                "author" => item.author = value,
                "year" => item.year = value,
                "doi" => item.doi = doi(&value).unwrap_or_default(),
                _ => {}
            }
        }
        item.raw.push_str("\n}");
        out.push(item);
    }
    Ok(out)
}

#[derive(Default)]
pub struct Library {
    pub targets: Vec<PathBuf>,
    pub used: BTreeSet<String>,
    pub declared: usize,
    pub at_root: bool,
    pub styled: bool,
    pub file: PathBuf,
    pub root: PathBuf,
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub style: String,
    pub dirty: BTreeSet<PathBuf>,
}
impl Library {
    pub fn inspect(mut input: Value) -> Result<Self> {
        let root = PathBuf::from(input["root"].as_str().context("No project")?);
        let file = PathBuf::from(input["file"].as_str().context("No file")?);
        let main = input["main"]
            .as_str()
            .map(PathBuf::from)
            .unwrap_or_else(|| file.clone());
        let Value::String(text) = input["text"].take() else {
            anyhow::bail!("Missing text")
        };
        let start = input["start"].as_u64().context("Invalid selection")? as usize;
        let end = input["end"].as_u64().context("Invalid selection")? as usize;
        ensure!(
            text.get(start..end).is_some() && file.starts_with(&root) && main.starts_with(&root),
            "Invalid manuscript selection"
        );
        let mut lib = Self {
            at_root: main == file,
            style: input["bibliographyStyle"].as_str().unwrap_or("").into(),
            start,
            end,
            file,
            root,
            dirty: input["dirtyFiles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(PathBuf::from))
                .collect(),
            ..Self::default()
        };
        let mut todo = vec![main.clone(), lib.file.clone()];
        let mut visited = BTreeSet::new();
        let mut total = 0;
        while let Some(path) = todo.pop() {
            if !visited.insert(path.clone()) {
                continue;
            }
            ensure!(visited.len() <= 1500, "Too many chapters.");
            let saved;
            let raw = if path == lib.file {
                &text
            } else {
                if !preview_root::plain(&lib.root, &path) || !path.is_file() {
                    continue;
                }
                saved = writing_files::read(&path)?;
                &saved
            };
            total += raw.len();
            ensure!(total <= 32 << 20, "The chapters exceed 32 MiB.");
            let dir = path.parent().context("Invalid folder")?;
            if path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("typ"))
            {
                let tree = typst_syntax::parse(raw);
                let mut stack = vec![LinkedNode::new(&tree)];
                while let Some(n) = stack.pop() {
                    match n.kind() {
                        K::ModuleInclude => {
                            if let Some(item) = n.cast::<ast::ModuleInclude>()
                                && let ast::Expr::Str(s) = item.source()
                                && let Some(p) = preview_root::target(&lib.root, dir, &s.get())
                                && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("typ"))
                            {
                                todo.push(p);
                            }
                        }
                        K::SetRule => {
                            lib.styled |= n
                                .children()
                                .any(|v| v.leaf_text().as_str() == "bibliography");
                        }
                        K::FuncCall => {
                            let Some(first) = n.children().next() else {
                                continue;
                            };
                            if first.leaf_text().as_str() == "bibliography" {
                                lib.declared += 1;
                                if let Some(call) = n.cast::<ast::FuncCall>() {
                                    for arg in call.args().items() {
                                        if let ast::Arg::Pos(ast::Expr::Str(name)) = arg {
                                            let p =
                                                preview_root::target(&lib.root, dir, &name.get())
                                                    .context("Bibliography outside the project")?;
                                            if p.extension()
                                                .is_some_and(|ext| ext.eq_ignore_ascii_case("bib"))
                                                && !lib.targets.contains(&p)
                                            {
                                                lib.targets.push(p);
                                            }
                                        }
                                    }
                                }
                            } else if first.leaf_text().as_str() == "cite" {
                                static LABEL: LazyLock<Regex> = LazyLock::new(|| {
                                    Regex::new(r#"^cite\(\s*(?:<([^>]+)>|label\("([^"]+)"\))"#)
                                        .unwrap()
                                });
                                if let Some(c) = LABEL.captures(&raw[n.range()]) {
                                    lib.used.insert(
                                        c.get(1).or_else(|| c.get(2)).unwrap().as_str().into(),
                                    );
                                }
                            }
                        }
                        K::Ref => {
                            lib.used.insert(
                                raw[n.range()]
                                    .trim_start_matches('@')
                                    .split('[')
                                    .next()
                                    .unwrap_or("")
                                    .into(),
                            );
                        }
                        _ => {}
                    }
                    stack.extend(n.children().rev());
                }
            } else {
                static KEYS: LazyLock<Regex> =
                    LazyLock::new(|| Regex::new(r"@([\w:.-]+)|\\cite\{([^}]+)\}").unwrap());
                for m in KEYS.captures_iter(raw) {
                    let keys = m.get(1).or_else(|| m.get(2)).unwrap().as_str();
                    lib.used.extend(
                        keys.split(',')
                            .map(|v| v.trim().trim_end_matches('.').to_owned()),
                    )
                }
            }
        }
        let literal_target = lib.targets.len() == 1;
        let auto = input["autoDoi"] == true;
        if lib.targets.is_empty() && !auto {
            for f in fs::read_dir(lib.file.parent().unwrap())?.flatten() {
                let path = f.path();
                if path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("bib"))
                    && f.file_type()?.is_file()
                {
                    lib.targets.push(path);
                    if lib.targets.len() >= 64 {
                        break;
                    }
                }
            }
            lib.targets.sort();
        }
        if lib.targets.is_empty() {
            lib.targets
                .push(main.parent().context("Invalid document")?.join("refs.bib"));
        }
        if auto {
            ensure!(
                lib.declared <= 1
                    && lib.targets.len() == 1
                    && (lib.declared == 0 && lib.at_root
                        || lib.declared == 1
                            && lib.targets[0].extension().is_some_and(|s| s == "bib")
                            && literal_target),
                "Choose a bibliography in Citations. The pasted DOI was kept."
            );
        }
        lib.text = text;
        Ok(lib)
    }
    pub fn entries(&self, bib: &Path) -> Result<Vec<Entry>> {
        self.validate(bib)?;
        if !bib.try_exists()? {
            return Ok(vec![]);
        }
        parse(&writing_files::read(bib)?)
    }
    fn validate(&self, bib: &Path) -> Result<()> {
        ensure!(
            self.targets.iter().any(|p| p == bib)
                && bib
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("bib"))
                && preview_root::plain(&self.root, bib.parent().context("Missing folder")?)
                && (!bib.try_exists()? || preview_root::plain(&self.root, bib) && bib.is_file()),
            "Choose a regular .bib file inside the project."
        );
        ensure!(!self.dirty.contains(bib), "Save the bibliography first.");
        Ok(())
    }
    pub fn bibliography(&self, bib: &Path, heading: bool) -> Result<String> {
        let parent = self.file.parent().context("Invalid file")?;
        let path = if let Ok(p) = bib.strip_prefix(parent) {
            p.to_string_lossy().replace('\\', "/")
        } else {
            format!(
                "/{}",
                bib.strip_prefix(&self.root)?
                    .to_string_lossy()
                    .replace('\\', "/")
            )
        };
        let style = match self.style.as_str() {
            _ if self.styled => "",
            "apa" => ", style: \"apa\"",
            "mla" => ", style: \"mla\"",
            "chicago" => ", style: \"chicago-author-date\"",
            _ => "",
        };
        Ok(format!(
            "#bibliography({}{}{})",
            serde_json::to_string(&path)?,
            style,
            if heading { ", title: none" } else { "" }
        ))
    }
    pub fn key_at(&self) -> String {
        let valid = |c: char| c.is_alphanumeric() || "._:-".contains(c);
        let a = self.text[..self.start].trim_end_matches(valid).len();
        let b = self.text.len() - self.text[self.end..].trim_start_matches(valid).len();
        self.text[a..b]
            .trim_start_matches('@')
            .trim_end_matches('.')
            .into()
    }
    fn pdf_path(&self, bib: &Path, key: &str) -> Result<PathBuf> {
        ensure!(
            !key.is_empty()
                && key.len() <= 150
                && key
                    .chars()
                    .all(|c| c.is_alphanumeric() || "._-".contains(c)),
            "Invalid PDF name"
        );
        let parent = bib.parent().context("Missing bibliography folder")?;
        ensure!(
            preview_root::plain(&self.root, parent) && parent.is_dir(),
            "Invalid bibliography folder"
        );
        Ok(bib.with_file_name(format!("{key}.pdf")))
    }

    pub fn attach(&self, bib: &Path, key: &str, source: &Path) -> Result<PathBuf> {
        use std::io::{Read, Write};
        const LIMIT: u64 = 512 << 20;
        let target = self.pdf_path(bib, key)?;
        ensure!(
            source.is_absolute()
                && source
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
                && source.symlink_metadata()?.is_file(),
            "Select a local PDF."
        );
        let mut input = std::fs::File::open(source)?;
        let len = input.metadata()?.len();
        ensure!((6..=LIMIT).contains(&len), "Select a PDF up to 512 MiB.");
        let mut magic = [0u8; 5];
        input.read_exact(&mut magic)?;
        ensure!(&magic == b"%PDF-", "Invalid PDF");
        let mut output = std::fs::File::create_new(&target)?;
        let write = (|| -> Result<()> {
            output.write_all(&magic)?;
            ensure!(
                std::io::copy(&mut input.take(len - 4), &mut output)? == len - 5,
                "The PDF changed during import"
            );
            output.flush()?;
            Ok(())
        })();
        if let Err(e) = write {
            drop(output);
            let _ = std::fs::remove_file(&target);
            return Err(e);
        }
        Ok(target)
    }
    pub fn pdf(&self, bib: &Path, key: &str) -> Result<PathBuf> {
        let path = self.pdf_path(bib, key)?;
        ensure!(
            preview_root::plain(&self.root, &path) && path.is_file(),
            "No PDF is attached."
        );
        Ok(path)
    }
    pub fn citation(&self, keys: &[String], only: bool, append: Option<&Path>) -> Result<Value> {
        let ext = self
            .file
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        let mut parts = Vec::new();
        for key in keys {
            let simple = key
                .chars()
                .all(|c| c.is_alphanumeric() || "._:-".contains(c));
            if ext == "typ" {
                let id = if simple && !key.starts_with('.') && !key.ends_with('.') {
                    if !only {
                        parts.push(format!("@{key}"));
                        continue;
                    }
                    format!("<{key}>")
                } else {
                    format!("label({})", serde_json::to_string(key)?)
                };
                parts.push(format!(
                    "#cite({id}{})",
                    if only { ", form: none" } else { "" }
                ));
            } else {
                ensure!(simple, "Choose a key without special characters.");
                parts.push(if ext == "tex" {
                    key.to_owned()
                } else {
                    format!("@{key}")
                });
            }
        }
        let mut insert = match ext.as_str() {
            "tex" => format!("\\cite{{{}}}", parts.join(",")),
            "typ" => parts.join(" "),
            _ => format!("[{}]", parts.join("; ")),
        };
        let mut start = self.start;
        let mut end = self.end;
        if self.text[..start].ends_with('@') {
            start -= 1
        }
        if let Some(path) = append {
            ensure!(
                ext == "typ" && self.declared == 0 && self.at_root,
                "Add the bibliography to your main document."
            );
            let line = self.text[..start]
                .trim_end()
                .rsplit('\n')
                .next()
                .unwrap_or("")
                .trim();
            let heading = line.starts_with('=')
                && matches!(
                    line.trim_start_matches('=').trim().to_lowercase().as_str(),
                    "参考文献" | "references" | "bibliography"
                );
            let code = self.bibliography(path, heading)?;
            if only && heading {
                insert.push('\n');
                insert.push_str(&code)
            } else {
                insert.push_str(&self.text[end..]);
                insert.push_str("\n\n");
                insert.push_str(&code);
                insert.push('\n');
                end = self.text.len();
            }
        }
        Ok(json!({"start":start,"end":end,"text":insert}))
    }
    pub fn pasted_doi(&self) -> Option<String> {
        let prefix = &self.text[..self.start];
        let line = prefix.rsplit('\n').next()?;
        if line.contains("//")
            || line.contains(['"', '`'])
            || prefix
                .lines()
                .filter(|l| l.trim_start().starts_with("```"))
                .count()
                % 2
                != 0
        {
            return None;
        }
        doi(&self.text[self.start..self.end])
    }
    pub fn append(&self, bib: &Path, item: &Entry) -> Result<String> {
        self.validate(bib)?;
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(bib)?;
        file.try_lock().context("The bibliography is in use.")?;
        let result = Self::append_locked(&file, item);
        // On Unix a concurrent fork can briefly hold a duplicate descriptor.
        // Release the lock even on early returns, before another append starts.
        file.unlock()?;
        result
    }

    fn append_locked(mut file: &fs::File, item: &Entry) -> Result<String> {
        ensure!(
            file.metadata()?.len() <= 8 << 20,
            "The bibliography exceeds 8 MiB."
        );
        let mut contents = String::new();
        file.read_to_string(&mut contents)?;
        let all = parse(contents.trim_start_matches('\u{feff}'))?;
        if let Some(e) = all.iter().find(|e| {
            !item.doi.is_empty() && e.doi == item.doi
                || !item.title.is_empty()
                    && item.title.eq_ignore_ascii_case(&e.title)
                    && item.author == e.author
                    && item.year == e.year
        }) {
            return Ok(e.key.clone());
        }
        let keys: BTreeSet<_> = all.iter().map(|e| e.key.to_lowercase()).collect();
        let mut stem: String = item
            .key
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || "_-".contains(*c))
            .take(80)
            .collect();
        if stem.is_empty() {
            stem = "ref".into()
        }
        let mut key = stem.clone();
        for i in 2.. {
            if !keys.contains(&key.to_lowercase()) {
                break;
            }
            key = format!("{stem}-{i}")
        }
        let mut data = item.raw.clone();
        data.insert_str(data.find('{').context("No BibTeX record")? + 1, &key);
        let last = contents.len() as u64;
        let bytes = format!("{}{data}\n", if last > 0 { "\n\n" } else { "" });
        ensure!(
            last + bytes.len() as u64 <= 8 << 20,
            "The bibliography exceeds 8 MiB."
        );
        if let Err(e) = file
            .write_all(bytes.as_bytes())
            .and_then(|_| file.sync_data())
        {
            file.set_len(last)?;
            return Err(e.into());
        }
        Ok(key)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bibliographies_and_keys() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let file = root.join("本文.typ");
        let bib = root.join("refs.bib");
        let text = "本文😀 @A. #include \"章.typ\"";
        fs::write(
            root.join("章.typ"),
            "#bibliography(\"refs.bib\")\n#cite(<B>)\n// @unused",
        )?;
        let lib = Library::inspect(
            json!({"root":root,"file":file,"text":text,"start":"本文😀 @".len(),"end":"本文😀 @A".len(),"autoDoi":true}),
        )?;
        assert_eq!(lib.declared, 1);
        assert_eq!(lib.used, BTreeSet::from(["A".into(), "B".into()]));
        assert_eq!(lib.key_at(), "A");
        let rows = parse(
            r#"@article{A, title={An {example}, vol. 2}, file={/example/test},year="2025",doi={10.1234/a}}
@book(B,author="Lee, May",title={Other})"#,
        )?;
        assert_eq!(rows[0].title, "An example, vol. 2");
        assert_eq!(rows[1].author, "Lee, May");
        assert_eq!(lib.append(&bib, &rows[0])?, "A");
        assert_eq!(lib.append(&bib, &rows[0])?, "A");
        assert!(!fs::read_to_string(&bib)?.contains("/example"));
        assert_eq!(lib.entries(&bib)?.len(), 1);
        let edit = lib.citation(&["A".into(), "B".into()], false, None)?;
        assert_eq!(edit["text"], "@A @B");
        assert_eq!(edit["start"], "本文😀 ".len());
        assert!(lib.pdf(&bib, "../../other").is_err());
        let source = bib.with_file_name("paper.pdf");
        std::fs::write(&source, b"wrong PDF")?;
        assert!(lib.attach(&bib, "A", &source).is_err());
        std::fs::write(&source, b"%PDF-1.5")?;
        assert_eq!(lib.attach(&bib, "A", &source)?, lib.pdf(&bib, "A")?);
        assert!(lib.attach(&bib, "A", &source).is_err());
        Ok(())
    }
    #[test]
    fn doi_context_and_scope() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let file = root.join("main.typ");
        let inspect = |prefix: &str| {
            let text = format!("{prefix}https://doi.org/10.1234/Example");
            Library::inspect(
                json!({"root":root,"file":file,"text":text,"start":prefix.len(),"end":text.len(),"autoDoi":true,"bibliographyStyle":"apa"}),
            )
        };
        let lib = inspect("= 参考文献\n")?;
        assert_eq!(lib.pasted_doi().as_deref(), Some("10.1234/example"));
        let edit = lib.citation(&["A".into()], true, Some(&lib.targets[0]))?;
        assert_eq!(
            edit["text"],
            "#cite(<A>, form: none)\n#bibliography(\"refs.bib\", style: \"apa\", title: none)"
        );
        assert!(inspect("// ")?.pasted_doi().is_none());
        assert!(inspect("#bibliography(name)\n").is_err());
        assert!(inspect("#bibliography(\"../x.bib\")\n").is_err());
        assert!(inspect("#set bibliography(style: \"mla\")\n")?.styled);
        assert!(doi("10.9999/../x").is_none());
        Ok(())
    }
}
