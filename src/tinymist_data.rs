// SPDX-License-Identifier: GPL-3.0-or-later
//! Tinymist data for explicit editor commands. No UI, helpers or startup work.
use super::{preview_root, writing_files};
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
};

pub fn insertion(data: &Value, text: String) -> Result<Value> {
    let start = data["start"].as_u64().context("Missing selection")?;
    let end = data["end"].as_u64().context("Missing selection")?;
    ensure!(start <= end, "Invalid selection");
    Ok(json!({"start":start,"end":end,"text":text}))
}

pub fn fonts(data: &Value) -> (Vec<String>, Vec<String>) {
    let used: HashSet<_> = data["used"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f["family"].as_str())
        .map(str::to_lowercase)
        .collect();
    let mut names: Vec<_> = data["families"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f["name"].as_str())
        .filter(|name| !name.is_empty() && !name.contains(char::is_control))
        .map(str::to_owned)
        .collect();
    names.sort_unstable();
    names.dedup();
    let active = names
        .iter()
        .filter(|s| used.contains(&s.to_lowercase()))
        .cloned()
        .collect();
    (names, active)
}

pub fn labels(data: &Value) -> Vec<String> {
    let mut seen = HashSet::new();
    data["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["name"].as_str())
        .map(|s| s.trim_matches(['<', '>']))
        .filter(|s| !s.is_empty() && !s.contains(char::is_control) && seen.insert(*s))
        .map(str::to_owned)
        .collect()
}

pub fn reference(name: &str, after_at: bool) -> String {
    if after_at {
        name.to_owned()
    } else {
        format!("@{name}")
    }
}

pub fn entry_path(dir: &Path, entry: &str) -> Result<PathBuf> {
    let rel = Path::new(entry);
    ensure!(
        dir.is_absolute()
            && !entry.contains(':')
            && (cfg!(windows) || !entry.contains('\\'))
            && rel
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
            && rel
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("typ")),
        "Invalid Typst entry"
    );
    let path = dir.join(rel);
    ensure!(
        preview_root::plain(dir, &path) && path.is_file(),
        "Invalid Typst entry"
    );
    Ok(path)
}

pub fn template_source(dir: &Path, path: &Path) -> Result<(String, Vec<String>)> {
    ensure!(
        preview_root::plain(dir, path) && path.metadata()?.len() <= 1 << 20,
        "Invalid or oversized template"
    );
    let extras = fs::read_dir(dir)?
        .flatten()
        .filter(|e| e.path() != path)
        .take(10)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let body = writing_files::read(path)?;
    ensure!(!body.trim().is_empty(), "Empty template");
    Ok((body, extras))
}

pub fn local_packages(base: &Path) -> Result<Vec<(String, PathBuf)>> {
    let root = base.join("local");
    let mut files = Vec::new();
    if !root.try_exists()? {
        return Ok(files);
    }
    ensure!(preview_root::plain(base, &root), "Invalid package folder");
    // Read just the package entrypoint. Never evaluate templates or follow
    // links during discovery. Support lib.typ for older manifest-less folders.
    let entry = regex::Regex::new(r#"(?m)^[ \t]*entrypoint[ \t]*=[ \t]*['"]([^'"\r\n]+)['"]"#)?;
    for pkg in fs::read_dir(&root)?.take(4096).flatten() {
        let parent = pkg.path();
        if !preview_root::plain(&root, &parent) || !parent.is_dir() {
            continue;
        }
        let Ok(versions) = fs::read_dir(&parent) else {
            continue;
        };
        for version in versions.take(256).flatten() {
            let dir = version.path();
            if !preview_root::plain(&parent, &dir) || !dir.is_dir() {
                continue;
            }
            let meta = dir.join("typst.toml");
            let name = match fs::symlink_metadata(&meta) {
                Ok(info)
                    if info.is_file()
                        && info.len() <= 262144
                        && preview_root::plain(&dir, &meta) =>
                {
                    let Ok(text) = writing_files::read(&meta) else {
                        continue;
                    };
                    let mut in_package = true;
                    let Some(name) = text.lines().find_map(|line| {
                        let line = line.trim_start();
                        if line.starts_with('[') {
                            in_package = line.starts_with("[package]");
                        }
                        if !in_package {
                            return None;
                        }
                        entry.captures(line).map(|capture| capture[1].to_owned())
                    }) else {
                        continue;
                    };
                    name
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => "lib.typ".into(),
                _ => continue,
            };
            if let Ok(path) = entry_path(&dir, &name) {
                files.push((
                    format!(
                        "@local/{}:{}",
                        pkg.file_name().to_string_lossy(),
                        version.file_name().to_string_lossy()
                    ),
                    path,
                ));
            }
            if files.len() >= 4096 {
                break;
            }
        }
        if files.len() >= 4096 {
            break;
        }
    }
    files.sort_unstable();
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn insertions_use_byte_positions_and_preserve_existing_reference_prefix() -> Result<()> {
        let data = json!({"start":"日本".len(),"end":"日本語".len(),"rows":[{"name":"<例>"},{"name":"例"},{"name":""}]});
        assert_eq!(labels(&data), vec!["例"]);
        assert_eq!(reference("例", true), "例");
        assert_eq!(reference("例", false), "@例");
        assert_eq!(
            insertion(&data, "= Example".into())?,
            json!({"start":6,"end":9,"text":"= Example"})
        );
        assert!(insertion(&json!({"start":9,"end":1}), "".into()).is_err());
        Ok(())
    }
    #[test]
    fn filter_fonts_without_changing_spelling() {
        let data = json!({"families":[{"name":"日本語"},{"name":"Name"},{"name":"Name"},{"name":""}],"used":[{"family":"NAME"}]});
        let (all, used) = fonts(&data);
        assert_eq!(all, vec!["Name", "日本語"]);
        assert_eq!(used, vec!["Name"]);
    }
    #[test]
    fn packages_and_templates_have_local_entries() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let base = tmp.path();
        let dir = base.join("local/example/0.2.0");
        fs::create_dir_all(dir.join("src"))?;
        let file = dir.join("src/例.typ");
        fs::write(&file, "= Example\r\n")?;
        fs::write(
            dir.join("typst.toml"),
            "[template]\nentrypoint = 'other.typ'\n[package]\nentrypoint = 'src/例.typ'\n",
        )?;
        assert_eq!(
            local_packages(base)?,
            vec![("@local/example:0.2.0".to_owned(), file.clone())]
        );
        let (text, extras) = template_source(&dir, &file)?;
        assert_eq!(text, "= Example\n");
        assert!(extras.contains(&"typst.toml".to_owned()));
        for bad in [
            "../outside.typ",
            "src/../src/例.typ",
            "/main.typ",
            "typst.toml",
            "C:\\file.typ",
        ] {
            assert!(entry_path(&dir, bad).is_err());
        }
        fs::write(
            dir.join("typst.toml"),
            "[package]\nentrypoint = '../outside.typ'",
        )?;
        assert!(local_packages(base)?.is_empty());
        Ok(())
    }
}
