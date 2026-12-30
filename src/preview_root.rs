// SPDX-License-Identifier: GPL-3.0-or-later
//! Bounded lookup for literal Typst includes. Never evaluate a project to guess its entry point.
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use typst_syntax::{SyntaxNode, ast};

pub(super) fn target(base: &Path, parent: &Path, raw: &str) -> Option<PathBuf> {
    if raw.starts_with(['@', '\\']) || raw.starts_with("//") || raw.contains([':', '\0']) {
        return None;
    }
    let mut path = if raw.starts_with('/') {
        base.to_owned()
    } else {
        parent.to_owned()
    };
    for part in Path::new(raw.trim_start_matches('/')).components() {
        match part {
            Component::Normal(name) => path.push(name),
            Component::CurDir => {}
            Component::ParentDir if path != base => {
                path.pop();
            }
            _ => return None,
        }
    }
    Some(path)
}

// Include aliases and calls through the standard library. A word in prose
// is harmless, so only reject identifiers when checking the syntax tree.
const EXTERNAL: &[&str] = &[
    "image",
    "read",
    "csv",
    "json",
    "toml",
    "yaml",
    "xml",
    "cbor",
    "bibliography",
    "datetime",
    "eval",
    "plugin",
    "sys",
    "std",
];

pub(super) fn static_sources(
    text: &str,
    base: &Path,
    dir: &Path,
    out: &mut BTreeSet<PathBuf>,
) -> bool {
    // Ordinary prose and math need no syntax tree, even for a long document.
    if !text.contains(['#', '$'])
        || !(text.contains("include")
            || text.contains("import")
            || EXTERNAL.iter().any(|&name| text.contains(name)))
    {
        return true;
    }
    includes(&typst_syntax::parse(text), base, dir, out)
}

// Keep collecting literal edges for root discovery even if reuse is unsafe.
fn includes(node: &SyntaxNode, base: &Path, dir: &Path, out: &mut BTreeSet<PathBuf>) -> bool {
    use typst_syntax::SyntaxKind as K;
    let mut known = match node.kind() {
        K::ModuleImport | K::Error => false,
        K::Ident | K::MathIdent => !EXTERNAL.contains(&node.leaf_text().as_str()),
        _ => true,
    };
    if let Some(include) = node.cast::<ast::ModuleInclude>() {
        if let ast::Expr::Str(s) = include.source()
            && let Some(p) = target(base, dir, &s.get())
        {
            out.insert(p);
        } else {
            known = false;
        }
    }
    for child in node.children() {
        known &= includes(child, base, dir, out);
    }
    known
}

type Parents = BTreeMap<PathBuf, Vec<PathBuf>>;

fn index_document(parents: &mut Parents, base: &Path, path: &Path, text: &str) {
    if !text.contains("include") {
        return;
    }
    let mut edges = BTreeSet::new();
    includes(
        &typst_syntax::parse(text),
        base,
        path.parent().unwrap_or(base),
        &mut edges,
    );
    for child in edges {
        parents.entry(child).or_default().push(path.to_owned());
    }
}

fn find_roots(parents: &Parents, file: &Path) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    let mut todo = vec![file.to_owned()];
    let mut found = Vec::new();
    while let Some(path) = todo.pop() {
        if !seen.insert(path.clone()) {
            continue;
        }
        if let Some(next) = parents.get(&path) {
            todo.extend(next.iter().cloned())
        } else if path != file {
            found.push(path)
        }
    }
    found.sort();
    found
}

pub const MAX_BYTES: usize = 4 * 1024 * 1024;
const LEVELS: usize = 12;

// Unsaved snapshots must have the same scope as the disk scan.
pub fn in_scope(base: &Path, file: &Path, candidate: &Path) -> bool {
    candidate.parent().is_some_and(|dir| {
        dir.starts_with(base) && file.ancestors().skip(1).take(LEVELS).any(|p| p == dir)
    })
}

// Restrict reads to the chapter directory and its ancestors in the trusted
// worktree. Do not guess based on an incomplete scan of a large directory.
pub fn discover<T: ToString>(
    base: &Path,
    file: &Path,
    mut edits: BTreeMap<PathBuf, T>,
) -> Option<Vec<PathBuf>> {
    let mut parents = Parents::new();
    let mut files = 96usize;
    let mut bytes = MAX_BYTES;
    let mut entries = 4096usize;
    let mut folder = file.parent()?;
    for _ in 0..LEVELS {
        if !folder.starts_with(base) || !plain(base, folder) {
            return None;
        }
        for entry in std::fs::read_dir(folder).ok()? {
            entries = entries.checked_sub(1)?;
            let entry = entry.ok()?;
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("typ"))
                || !entry.file_type().ok()?.is_file()
                || !plain(folder, &path)
            {
                continue;
            }
            files = files.checked_sub(1)?;
            let text = if let Some(text) = edits.remove(&path) {
                text.to_string()
            } else {
                let f = std::fs::File::open(&path).ok()?;
                if f.metadata().ok()?.len() > bytes as u64 {
                    return None;
                }
                let mut s = String::new();
                f.take(bytes as u64 + 1).read_to_string(&mut s).ok()?;
                s
            };
            bytes = bytes.checked_sub(text.len())?;
            index_document(&mut parents, base, &path, &text);
        }
        if folder == base {
            return Some(find_roots(&parents, file));
        }
        folder = folder.parent()?;
    }
    None
}

pub fn plain(base: &Path, path: &Path) -> bool {
    if !path.starts_with(base) || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    for part in path.ancestors() {
        if part == base {
            return true;
        }
        let Ok(info) = part.symlink_metadata() else {
            return false;
        };
        if info.is_symlink() {
            return false;
        }
        #[cfg(windows)]
        if std::os::windows::fs::MetadataExt::file_attributes(&info) & 0x400 != 0 {
            return false;
        }
    }
    false
}

// Commit in the destination directory. A short read, full disk or locked
// destination must leave the user's previous file intact.
pub fn replace_file(
    dest: &Path,
    write: impl FnOnce(&mut std::fs::File) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(dest.parent().unwrap_or(Path::new(".")))?;
    write(tmp.as_file_mut())?;
    tmp.persist(dest)?;
    Ok(())
}

pub fn write_pdf(dest: &Path, mut source: impl Read) -> anyhow::Result<()> {
    use std::io::Write;
    let mut signature = [0; 5];
    source.read_exact(&mut signature)?;
    anyhow::ensure!(
        dest.extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("pdf"))
            && &signature == b"%PDF-",
        "Invalid PDF export"
    );
    replace_file(dest, |out| {
        out.write_all(&signature)?;
        std::io::copy(&mut source, out)?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots(base: &Path, file: &Path, docs: BTreeMap<PathBuf, String>) -> Vec<PathBuf> {
        let mut parents = Parents::new();
        for (path, text) in docs {
            index_document(&mut parents, base, &path, &text);
        }
        find_roots(&parents, file)
    }

    #[test]
    fn snapshots_only_cover_searchable_ancestors() {
        let base = Path::new("project");
        let file = base.join("paper/chapters/a.typ");
        assert!(in_scope(base, &file, &base.join("b.typ")));
        assert!(in_scope(base, &file, &base.join("paper/main.typ")));
        assert!(in_scope(base, &file, &file));
        assert!(!in_scope(base, &file, &base.join("other/draft.typ")));
        assert!(!in_scope(base, &file, Path::new("outside.typ")));
        let deep = base.join("sub/".repeat(LEVELS)).join("a.typ");
        assert!(!in_scope(base, &deep, &base.join("main.typ")));
    }

    #[test]
    fn saved_and_unsaved_chapters_and_atomic_export() {
        let dir = std::env::temp_dir().join(format!(
            "typst-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let chapter = dir.join("結果.typ");
        let root = dir.join("全体.typ");
        std::fs::write(&chapter, "= 結果").unwrap();
        std::fs::write(&root, r#"#include "結果.typ""#).unwrap();
        assert_eq!(
            discover::<String>(&dir, &chapter, BTreeMap::new()).unwrap(),
            [root.clone()]
        );
        assert!(
            discover(
                &dir,
                &chapter,
                BTreeMap::from([(root.clone(), "= Standalone")])
            )
            .unwrap()
            .is_empty()
        );
        let large = dir.join("large.typ");
        std::fs::File::create(&large)
            .unwrap()
            .set_len(MAX_BYTES as u64 + 1)
            .unwrap();
        assert!(discover::<String>(&dir, &chapter, BTreeMap::new()).is_none());
        assert_eq!(
            discover(&dir, &chapter, BTreeMap::from([(large.clone(), "")])).unwrap(),
            [root.clone()]
        );
        std::fs::remove_file(large).unwrap();
        let out = dir.join("出力.pdf");
        std::fs::write(&out, b"old").unwrap();
        let count = || std::fs::read_dir(out.parent().unwrap()).unwrap().count();
        let before = count();
        assert!(replace_file(&out, |_| anyhow::bail!("interrupted")).is_err());
        assert_eq!(count(), before);
        assert!(write_pdf(&out, &b"incomplete"[..]).is_err());
        assert_eq!(std::fs::read(&out).unwrap(), b"old");
        assert!(write_pdf(&chapter, &b"%PDF-1.7"[..]).is_err());
        write_pdf(&out, &b"%PDF-1.7 test"[..]).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"%PDF-1.7 test");
        for file in [chapter, root, out] {
            std::fs::remove_file(file).unwrap()
        }
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn nested_includes_comments_and_multiple_papers() {
        let base = Path::new("paper");
        let file = base.join("章/実験.typ");
        let mut docs=BTreeMap::from([
            (base.join("章/index.typ"),r#"#include "実験.typ""#.into()),
            (base.join("論文.typ"),r#"#include "章/index.typ""#.into()),
            (base.join("例.typ"),"// #include \"章/実験.typ\"\n#import \"章/実験.typ\": *\n\x60#include \"章/実験.typ\"\x60".into()),
        ]);
        assert_eq!(roots(base, &file, docs.clone()), [base.join("論文.typ")]);
        docs.insert(base.join("slides.typ"), r#"#include "/章/実験.typ""#.into());
        assert_eq!(roots(base, &file, docs.clone()).len(), 2);
        assert!(roots(base, &base.join("論文.typ"), docs).is_empty());
    }
    #[test]
    fn cycle_and_escape_have_no_implied_root() {
        let base = Path::new("paper");
        let file = base.join("a.typ");
        let docs = BTreeMap::from([
            (file.clone(), r#"#include "b.typ""#.into()),
            (base.join("b.typ"), r#"#include "a.typ""#.into()),
        ]);
        assert!(roots(base, &file, docs).is_empty());
        assert!(target(base, base, "../a.typ").is_none());
        assert!(target(base, base, "//server/share/a.typ").is_none());
    }
}
