// SPDX-License-Identifier: GPL-3.0-or-later
//! Read a saved document only on request. Draft and Edit never write to its tree.
use super::{preview_root, saved_preview};
use anyhow::{Context as _, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{BufReader, Read},
    path::{Path, PathBuf},
    sync::Arc,
};
use typst_syntax::{LinkedNode, SyntaxKind as K, ast};

const MAX_TEXT: u64 = 32 << 20;
const MAX_ASSETS: u64 = 512 << 20;
type Sources = Vec<(PathBuf, String)>;

#[derive(Clone, Copy, PartialEq)]
enum Purpose {
    Draft,
    Edit,
    Locate,
    Outline,
}

#[derive(Default)]
struct Document {
    seen: BTreeSet<PathBuf>,
    assets: BTreeSet<PathBuf>,
    hash: Sha256,
    sources: Sources,
    headings: Vec<(String, PathBuf, u32)>,
    bytes: u64,
}

fn local(root: &Path, parent: &Path, name: &str) -> Option<PathBuf> {
    let path = preview_root::target(root, parent, name)?;
    (preview_root::plain(root, &path) && path.is_file()).then_some(path)
}

fn ratio(path: &Path) -> Option<f64> {
    // Inspect headers only. Do not decompress the source image.
    let input = BufReader::new(File::open(path).ok()?);
    let (w, h) = image::ImageReader::new(input)
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    let r = h as f64 / w as f64;
    (r > 0. && r < 100.).then_some(r)
}

fn length(value: &str) -> Option<&str> {
    let start = value.find(|c: char| !c.is_ascii_digit() && c != '.')?;
    let (n, unit) = value.split_at(start);
    (matches!(unit, "%" | "pt" | "mm" | "cm" | "in" | "em") && n.parse::<f64>().ok()?.is_finite())
        .then_some(value)
}

fn placeholder(node: &LinkedNode<'_>, raw: &str, root: &Path, parent: &Path) -> Option<String> {
    let call = node.cast::<ast::FuncCall>()?;
    let kind = &raw[node.children().next()?.range()];
    let asset = match kind {
        "image" => {
            let name = call.args().items().find_map(|arg| match arg {
                ast::Arg::Pos(expr) => Some(expr),
                _ => None,
            })?;
            let ast::Expr::Str(name) = name else {
                return None;
            };
            Some(local(root, parent, &name.get())?)
        }
        "cetz.canvas" | "fletcher.diagram" => None,
        "canvas" if raw.contains("@preview/cetz:") => None,
        "diagram" if raw.contains("@preview/fletcher:") => None,
        _ => return None,
    };
    let mut width = None;
    let mut height = None;
    let args = node.children().find(|child| child.kind() == K::Args)?;
    for named in args.children().filter(|child| child.kind() == K::Named) {
        let (key, value) = raw[named.range()].split_once(':')?;
        match key.trim() {
            "width" => width = length(value.trim()),
            "height" => height = length(value.trim()),
            _ => {}
        }
    }
    let height = if let Some(h) = height {
        h.to_owned()
    } else if let (Some(path), Some(w)) = (&asset, width)
        && let Some(r) = ratio(path)
    {
        format!(
            "{}{w} * {r:.8}",
            if w.ends_with('%') {
                "size.width * "
            } else {
                ""
            }
        )
    } else {
        "30mm".into()
    };
    let label = asset
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .unwrap_or(kind);
    let label = label
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>();
    let block = format!(
        r##"block(width: {}, height: {height}, fill: rgb("#e4eeec"), clip: true, align(center + horizon, text(size: 8pt, fill: rgb("#295850"), {})))"##,
        width.unwrap_or("100%"),
        serde_json::to_string(&label).ok()?
    );
    Some(if height.starts_with("size.") {
        format!("layout(size => {block})")
    } else {
        block
    })
}

impl Document {
    fn read(root: &Path, file: &Path, purpose: Purpose) -> Result<Self> {
        let mut doc = Self::default();
        doc.scan(root, file, purpose, 0)?;
        Ok(doc)
    }

    fn scan(&mut self, root: &Path, file: &Path, purpose: Purpose, depth: usize) -> Result<()> {
        if !self.seen.insert(file.to_owned()) {
            return Ok(());
        }
        ensure!(
            depth < 96 && self.seen.len() <= 1500,
            "Too many included files"
        );
        ensure!(
            preview_root::plain(root, file)
                && file.is_file()
                && file
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("typ")),
            "Invalid Typst source"
        );
        let parent = file.parent().context("Missing source directory")?;
        let mut raw = String::new();
        File::open(file)?
            .take(MAX_TEXT - self.bytes + 1)
            .read_to_string(&mut raw)?;
        self.bytes += raw.len() as u64;
        ensure!(self.bytes <= MAX_TEXT, "The document exceeds 32 MiB.");
        if matches!(purpose, Purpose::Edit | Purpose::Locate) {
            self.hash.update(file.as_os_str().as_encoded_bytes());
            self.hash.update([0]);
            self.hash.update(Sha256::digest(raw.as_bytes()));
        }

        if raw.starts_with('\u{feff}') {
            raw.remove(0);
        }
        let tree = typst_syntax::parse(&raw);
        let mut stack = vec![LinkedNode::new(&tree)];
        let mut rewritten = String::new();
        let (mut cursor, mut row) = (0, 0);
        while let Some(node) = stack.pop() {
            match node.kind() {
                K::ModuleInclude | K::ModuleImport => {
                    let expr = match node.kind() {
                        K::ModuleInclude => node.cast::<ast::ModuleInclude>().map(|m| m.source()),
                        _ => node.cast::<ast::ModuleImport>().map(|m| m.source()),
                    };
                    if let Some(ast::Expr::Str(s)) = expr {
                        if let Some(path) = local(root, parent, &s.get()) {
                            if path
                                .extension()
                                .is_some_and(|x| x.eq_ignore_ascii_case("typ"))
                            {
                                self.scan(root, &path, purpose, depth + 1)?;
                            } else if purpose != Purpose::Outline {
                                self.assets.insert(path);
                            }
                        }
                        continue;
                    }
                }
                K::Heading if purpose == Purpose::Outline && self.headings.len() < 20_000 => {
                    row += raw[cursor..node.offset()]
                        .bytes()
                        .filter(|&b| b == b'\n')
                        .count() as u32;
                    cursor = node.offset();
                    let heading = raw[node.range()].trim();
                    let title = heading.trim_start_matches('=');
                    let indent = heading.len().saturating_sub(title.len() + 1).min(9);
                    self.headings.push((
                        format!("{}{}", "    ".repeat(indent), title.trim()),
                        file.to_owned(),
                        row,
                    ));
                }
                K::FuncCall if purpose == Purpose::Draft => {
                    if let Some(block) = placeholder(&node, &raw, root, parent) {
                        rewritten.push_str(&raw[cursor..node.offset()]);
                        rewritten.push_str(&block);
                        cursor = node.range().end;
                        // Omit only this reference. A second read of the same
                        // image as data still needs the original asset.
                        continue;
                    }
                }
                K::Str if purpose != Purpose::Outline => {
                    if let Some(s) = node.cast::<ast::Str>() {
                        let name = s.get();
                        let ext = Path::new(name.as_str())
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or_default();
                        let data = matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "typ"
                                | "bib"
                                | "yml"
                                | "yaml"
                                | "csl"
                                | "png"
                                | "svg"
                                | "gif"
                                | "jpg"
                                | "jpeg"
                                | "webp"
                                | "pdf"
                                | "bmp"
                                | "csv"
                                | "tsv"
                                | "json"
                                | "toml"
                                | "xml"
                                | "cbor"
                        );
                        let input = node
                            .parent()
                            .and_then(|n| n.parent())
                            .filter(|n| n.kind() == K::FuncCall)
                            .and_then(|n| n.children().next())
                            .is_some_and(|n| {
                                matches!(
                                    &raw[n.range()],
                                    "read"
                                        | "image"
                                        | "csv"
                                        | "json"
                                        | "yaml"
                                        | "toml"
                                        | "xml"
                                        | "bibliography"
                                        | "cbor"
                                )
                            });
                        if (data || input)
                            && let Some(path) = local(root, parent, &name)
                        {
                            self.assets.insert(path);
                        }
                    }
                }
                _ => {}
            }
            stack.extend(node.children().rev());
        }
        match purpose {
            Purpose::Draft => {
                rewritten.push_str(&raw[cursor..]);
                self.sources.push((file.to_owned(), rewritten));
            }
            Purpose::Locate => {
                if raw.contains("\r\n") {
                    raw = raw.replace("\r\n", "\n");
                }
                self.sources.push((file.to_owned(), raw));
            }
            _ => {}
        }
        Ok(())
    }

    fn stamp(&self) -> Result<String> {
        let mut hash = self.hash.clone();
        for path in self.assets.difference(&self.seen) {
            let meta = path.metadata()?;
            hash.update(path.as_os_str().as_encoded_bytes());
            hash.update([0]);
            hash.update(meta.len().to_le_bytes());
            hash.update(
                meta.modified()?
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_nanos()
                    .to_le_bytes(),
            );
        }
        Ok(format!("{:x}", hash.finalize()))
    }

    fn mirror(self, root: &Path, dir: &Path) -> Result<()> {
        let target = |path: &Path| -> Result<PathBuf> {
            let dest = dir.join(path.strip_prefix(root)?);
            fs::create_dir_all(dest.parent().context("Missing folder")?)?;
            Ok(dest)
        };
        for (file, raw) in self.sources {
            fs::write(target(&file)?, raw)?;
        }
        let mut left = MAX_ASSETS;
        for path in self.assets.difference(&self.seen) {
            ensure!(
                preview_root::plain(root, path) && path.is_file(),
                "Invalid asset path"
            );
            let mut src = File::open(path)?.take(left + 1);
            let mut dst = File::create_new(target(path)?)?;
            let n = std::io::copy(&mut src, &mut dst)?;
            left = left
                .checked_sub(n)
                .context("Draft assets exceed 512 MiB. Use PDF instead.")?;
        }
        Ok(())
    }
}

pub(super) fn headings(root: &Path, file: &Path) -> Result<Vec<(String, PathBuf, u32)>> {
    Ok(Document::read(root, file, Purpose::Outline)?.headings)
}

pub(super) async fn draft(
    binary: &Path,
    root: &Path,
    file: &Path,
    options: &Value,
) -> Result<Arc<saved_preview::Output>> {
    let dir = tempfile::tempdir()?;
    Document::read(root, file, Purpose::Draft)?.mirror(root, dir.path())?;
    let main = dir.path().join(file.strip_prefix(root)?);
    saved_preview::draft_pdf(binary, dir.path(), &main, root, options).await
}

pub(super) async fn editable(
    binary: &Path,
    root: &Path,
    file: &Path,
    options: &Value,
) -> Result<(Arc<saved_preview::Output>, String)> {
    let stamp = Document::read(root, file, Purpose::Edit)?.stamp()?;
    let pdf = saved_preview::pdf(binary, root, file, options).await?;
    ensure!(
        Document::read(root, file, Purpose::Edit)?.stamp()? == stamp,
        "The document changed during compilation. Refresh the PDF."
    );
    Ok((pdf, stamp))
}

pub(super) fn verified(root: &Path, file: &Path, stamp: &str) -> Result<Sources> {
    let doc = Document::read(root, file, Purpose::Locate)?;
    ensure!(
        doc.stamp()? == stamp,
        "The document changed. Refresh the PDF before editing."
    );
    Ok(doc.sources)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    fn fixture() -> Result<(tempfile::TempDir, PathBuf, PathBuf)> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let main = root.join("Main file.typ");
        let chapter = root.join("chapters/章.typ");
        fs::create_dir(root.join("chapters"))?;
        fs::write(
            &main,
            "= Introduction\n#include \"chapters/章.typ\"\n= End\n",
        )?;
        fs::write(
            &chapter,
            "\u{feff}== Result\r\n#image(\"/chart.png\", width: 40%)\r\n#read(\"../file.dat\")",
        )?;
        fs::write(root.join("file.dat"), "data")?;
        image::RgbImage::new(20, 10).save(root.join("chart.png"))?;
        Ok((dir, main, chapter))
    }

    #[test]
    fn mirror_is_private_and_only_copies_used_assets() -> Result<()> {
        let (dir, main, chapter) = fixture()?;
        let root = dir.path();
        let mirror = tempfile::tempdir()?;
        let original = fs::read(&chapter)?;
        Document::read(root, &main, Purpose::Draft)?.mirror(root, mirror.path())?;
        let edited = fs::read_to_string(mirror.path().join("chapters/章.typ"))?;
        assert!(edited.contains("size.width * 40% * 0.5"), "{edited}");
        assert!(!mirror.path().join("chart.png").exists());
        assert_eq!(fs::read(mirror.path().join("file.dat"))?, b"data");
        assert_eq!(fs::read(&chapter)?, original);
        fs::write(
            &chapter,
            r#"#image("/chart.png")
#read("/chart.png", encoding: none)
#cetz.canvas({let a = (1,2)})
#fletcher.diagram(node((0,0)))
`#image("ignore.png")`
// #image("ignore.png")"#,
        )?;
        let mirror = tempfile::tempdir()?;
        Document::read(root, &main, Purpose::Draft)?.mirror(root, mirror.path())?;
        assert!(mirror.path().join("chart.png").exists());
        let text = fs::read_to_string(mirror.path().join("chapters/章.typ"))?;
        assert_eq!(text.matches("block(width:").count(), 3);
        assert_eq!(text.matches("ignore.png").count(), 2);
        Ok(())
    }

    #[test]
    fn outlines_follow_includes_and_edits_check_saved_text_and_data() -> Result<()> {
        let (dir, main, chapter) = fixture()?;
        let root = dir.path();
        let list = headings(root, &main)?;
        assert_eq!(list.len(), 3);
        assert_eq!(list[1].1, chapter);
        assert_eq!(list[2].2, 2);
        let stamp = Document::read(root, &main, Purpose::Edit)?.stamp()?;
        let text = verified(root, &main, &stamp)?;
        assert!(
            text.iter()
                .any(|(p, s)| p == &chapter && s.starts_with("== Result\n"))
        );
        fs::write(root.join("file.dat"), "changed")?;
        assert!(verified(root, &main, &stamp).is_err());
        let stamp = Document::read(root, &main, Purpose::Edit)?.stamp()?;
        fs::write(&chapter, "== Other")?;
        assert!(verified(root, &main, &stamp).is_err());
        fs::write(&chapter, "#include \"../Main file.typ\"")?;
        assert_eq!(headings(root, &main)?.len(), 2);
        Ok(())
    }

    #[test]
    #[ignore = "runs with the bundled Tinymist"]
    fn draft_and_edit_render_real_pages() -> Result<()> {
        let binary =
            PathBuf::from(std::env::var_os("VEZ_TEST_TINYMIST").unwrap_or_else(OsString::new));
        let (dir, main, chapter) = fixture()?;
        let root = dir.path();
        let data = fs::read(&chapter)?;
        let draft = smol::block_on(draft(&binary, root, &main, &Value::Null))?;
        let (edit, stamp) = smol::block_on(editable(&binary, root, &main, &Value::Null))?;
        assert_ne!(fs::read(&draft.path)?, fs::read(&edit.path)?);
        assert_eq!(fs::read(&chapter)?, data);
        assert_eq!(verified(root, &main, &stamp)?.len(), 2);
        fs::write(&chapter, "#invalid_variable")?;
        assert!(verified(root, &main, &stamp).is_err());
        assert!(edit.path.is_file() && draft.path.is_file());
        Ok(())
    }
}
