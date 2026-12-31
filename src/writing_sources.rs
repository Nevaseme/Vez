// SPDX-License-Identifier: GPL-3.0-or-later
//! Bounded project-local note navigation and explicitly selected source archives.
use super::preview_root::{plain, target};
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

fn extension(file: &Path) -> String {
    file.extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub fn note(file: &Path) -> bool {
    matches!(
        extension(file).as_str(),
        "md" | "markdown" | "mdx" | "mdc" | "mdwn"
    )
}

fn notes(root: &Path) -> Result<BTreeSet<PathBuf>> {
    let mut dirs = vec![root.to_owned()];
    let mut paths = BTreeSet::new();
    let mut visited = 0;
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            visited += 1;
            ensure!(visited <= 30_000, "Choose a smaller folder.");
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let path = entry.path();
            if name.starts_with('.') || matches!(name, "target" | "node_modules" | "build") {
                continue;
            }
            let kind = entry.file_type()?;
            if kind.is_dir() && plain(root, &path) {
                dirs.push(path);
            } else if kind.is_file() && note(&path) && plain(root, &path) {
                paths.insert(path);
                ensure!(paths.len() <= 2000, "Choose a smaller notes folder.");
            }
        }
    }
    Ok(paths)
}

fn names(content: &str) -> impl Iterator<Item = &str> {
    content.split("[[").skip(1).filter_map(|s| {
        let (v, _) = s.split_once("]]")?;
        if v.contains(['\n', '\r', '[', ']']) {
            return None;
        }
        let name = v.split(['|', '#']).next()?.trim();
        (!name.is_empty() && name.len() <= 1024).then_some(name)
    })
}

fn key(p: &Path) -> String {
    let text = p.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}

pub fn links(root: &Path, active: &Path, text: &str, ja: bool) -> Result<Value> {
    ensure!(
        root.is_absolute() && plain(root, active) && note(active),
        "Choose a local Markdown file."
    );
    let mut paths = notes(root)?;
    paths.insert(active.to_owned());
    let mut by_path = BTreeMap::new();
    let mut by_name = BTreeMap::<_, Vec<_>>::new();
    for path in &paths {
        by_path.insert(key(path), path);
        by_name
            .entry(key(Path::new(path.file_name().unwrap())))
            .or_default()
            .push(path);
    }
    let mut result = BTreeMap::new();
    let mut budget = 32usize << 20;
    let mut refs = 0;
    let mut seen = BTreeSet::new();
    for path in &paths {
        let current = path == active;
        let mut bytes = Vec::new();
        let body = if current {
            std::borrow::Cow::Borrowed(text)
        } else {
            File::open(path)?
                .take(budget as u64 + 1)
                .read_to_end(&mut bytes)?;
            budget = budget
                .checked_sub(bytes.len())
                .context("Notes exceed 32 MiB.")?;
            String::from_utf8_lossy(&bytes)
        };
        for raw in names(&body) {
            refs += 1;
            ensure!(refs <= 100_000, "Too many note links.");
            let mut name = raw.replace('\\', "/");
            if !note(Path::new(&name)) {
                name.push_str(".md");
            }
            let Some(to) = target(root, path.parent().unwrap(), &name) else {
                continue;
            };
            let local = by_path.get(&key(&to));
            if !current {
                if local.is_some_and(|p| *p == active)
                    || (local.is_none()
                        && !name.contains('/')
                        && key(Path::new(&name)) == key(Path::new(active.file_name().unwrap())))
                {
                    result.insert((1, key(path.strip_prefix(root)?)), Some(path));
                    break;
                }
                continue;
            }
            if !seen.insert(name.clone()) {
                continue;
            }
            let targets = if let Some(p) = local {
                std::slice::from_ref(p)
            } else if !name.contains('/') {
                by_name
                    .get(&key(Path::new(&name)))
                    .map(Vec::as_slice)
                    .unwrap_or(&[])
            } else {
                &[]
            };
            if targets.is_empty() {
                result.insert((2, raw.to_string()), None);
                ensure!(result.len() <= 8192, "Too many note links.");
            }
            for p in targets {
                result.insert((0, key(p.strip_prefix(root)?)), Some(*p));
            }
        }
    }
    let prefixes = if ja {
        ["開く", "参照元", "未作成"]
    } else {
        ["Open", "Backlink", "Missing"]
    };
    let mut rows = Vec::new();
    for ((kind, mut display), path) in result {
        if let Some(p) = path {
            display = p.strip_prefix(root)?.to_string_lossy().replace('\\', "/");
        }
        rows.push(json!({"label":format!("{}   {}",prefixes[kind],display),"open":path}));
    }
    Ok(Value::Array(rows))
}

fn archive_entry(root: &Path, path: &Path) -> Result<String> {
    ensure!(
        plain(root, path) && path.is_file(),
        "Invalid archive source."
    );
    ensure!(
        matches!(
            extension(path).as_str(),
            "typ"
                | "bib"
                | "yaml"
                | "yml"
                | "csv"
                | "tsv"
                | "toml"
                | "png"
                | "jpg"
                | "jpeg"
                | "webp"
                | "gif"
                | "svg"
                | "pdf"
                | "tex"
                | "qmd"
                | "csl"
                | "json"
        ) || note(path),
        "Unexpected archive entry."
    );
    let mut parts = Vec::new();
    for piece in path.strip_prefix(root)?.iter() {
        let s = piece.to_str().context("Invalid filename")?;
        ensure!(
            !s.starts_with('.')
                && !s.ends_with([' ', '.'])
                && !s.contains(['\\', ':', '/'])
                && !s.chars().any(char::is_control),
            "Excluded private or invalid file."
        );
        parts.push(s);
    }
    let name = parts.join("/");
    ensure!(
        !name.to_ascii_lowercase().ends_with(".vez-review.json"),
        "Excluded private file."
    );
    Ok(name)
}

pub fn archive(root: &Path, files: &[PathBuf], dest: &Path) -> Result<()> {
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};
    ensure!(
        root.is_absolute()
            && dest.is_absolute()
            && extension(dest) == "zip"
            && !dest.try_exists()?
            && !dest.is_symlink(),
        "Choose a new .zip file."
    );
    ensure!(
        (1..5000).contains(&files.len()),
        "Select 1 to 4999 source files."
    );
    let mut part =
        tempfile::NamedTempFile::new_in(dest.parent().context("No destination folder")?)?;
    let mut zip = ZipWriter::new(part.as_file_mut());
    let mut entries = BTreeSet::new();
    let mut budget = 512u64 << 20;
    for path in files {
        let name = archive_entry(root, path)?;
        ensure!(
            entries.insert(name.to_lowercase()),
            "Duplicate archive entry."
        );
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        ensure!(size <= budget, "Archive input exceeds 512 MiB.");
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(1));
        zip.start_file(name, options)?;
        ensure!(
            io::copy(&mut file.take(size + 1), &mut zip)? == size,
            "Source changed during export."
        );
        budget -= size;
    }
    zip.finish()?.sync_all()?;
    part.persist_noclobber(dest)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_paths_precede_basename_fallback_and_unsaved_links_win() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::create_dir(root.join("sub"))?;
        fs::create_dir(root.join(".hidden"))?;
        let active = root.join("sub/current.md");
        fs::write(&active, "[[stale]]")?;
        fs::write(root.join("sub/same.md"), "[[current|alias]]")?;
        fs::write(root.join("same.md"), "")?;
        fs::write(root.join("文献.markdown"), "[[sub/current#heading]]")?;
        fs::write(root.join("other.md"), "")?;
        fs::write(root.join(".hidden/private.md"), "[[current]]")?;
        let rows = links(
            root,
            &active,
            "[[same]] [[other]] [[../文献.markdown|本文]] [[missing]] [[../../outside]]",
            false,
        )?;
        let names: Vec<_> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["label"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "Open   other.md",
                "Open   sub/same.md",
                "Open   文献.markdown",
                "Backlink   sub/same.md",
                "Backlink   文献.markdown",
                "Missing   missing"
            ]
        );
        Ok(())
    }
    #[test]
    fn selected_files_only_and_no_partial_or_private_exports() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let sub = root.join("chapters");
        fs::create_dir(&sub)?;
        let file = sub.join("本文.typ");
        fs::write(&file, "= Example")?;
        let dest = root.join("submission.zip");
        for invalid in [
            ".private.json",
            "paper.typ.vez-review.JSON",
            "tool.exe",
            "data.zip",
        ] {
            let bad = root.join(invalid);
            fs::write(&bad, "x")?;
            assert!(archive(root, &[file.clone(), bad], &dest).is_err());
            assert!(!dest.exists());
        }
        assert!(archive(root, &[file.clone(), file.clone()], &dest).is_err());
        archive(root, std::slice::from_ref(&file), &dest)?;
        assert!(archive(root, &[file], &dest).is_err());
        let mut zip = zip::ZipArchive::new(File::open(&dest)?)?;
        assert_eq!(zip.len(), 1);
        let mut s = String::new();
        zip.by_name("chapters/本文.typ")?.read_to_string(&mut s)?;
        assert_eq!(s, "= Example");
        Ok(())
    }
}
