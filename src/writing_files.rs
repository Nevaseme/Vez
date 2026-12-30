// SPDX-License-Identifier: GPL-3.0-or-later
//! Files created by explicit writing commands. No watchers or resident helpers.
use anyhow::{Context as _, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub(super) fn create(dest: &Path, extensions: &[&str], bytes: &[u8]) -> Result<()> {
    ensure!(
        dest.is_absolute()
            && dest
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| extensions.iter().any(|e| e.eq_ignore_ascii_case(ext))),
        "Select a new {} file",
        extensions.join(" / ")
    );
    let mut f = File::create_new(dest)?;
    if let Err(e) = f.write_all(bytes).and_then(|_| f.flush()) {
        drop(f);
        let _ = fs::remove_file(dest);
        return Err(e.into());
    }
    Ok(())
}
pub(super) fn history_dir(data: &Path, source: &Path) -> PathBuf {
    // Preserve the previous Windows directory naming scheme.
    let name = source.to_string_lossy();
    let bytes = if cfg!(windows) {
        name.to_uppercase()
    } else {
        name.into_owned()
    };
    data.join("writing-drafts")
        .join(format!("{:x}", Sha256::digest(bytes.as_bytes())))
}

pub(super) fn drafts(dir: &Path) -> Result<Vec<PathBuf>> {
    if !dir.try_exists()? {
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|s| s == "txt")
            && path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.len() == 21 && s.bytes().all(|b| b.is_ascii_digit()))
            && entry.file_type()?.is_file()
        {
            paths.push(path);
        }
    }
    paths.sort_unstable_by(|a, b| b.cmp(a));
    Ok(paths)
}

pub(super) fn read(path: &Path) -> Result<String> {
    ensure!(
        path.symlink_metadata()?.is_file(),
        "Select a regular document."
    );
    let mut raw = String::new();
    File::open(path)?
        .take((8 << 20) + 1)
        .read_to_string(&mut raw)?;
    ensure!(raw.len() <= 8 << 20, "Drafts are limited to 8 MiB.");
    if raw.starts_with('\u{feff}') {
        raw.remove(0);
    }
    if raw.contains("\r\n") {
        raw = raw.replace("\r\n", "\n");
    }
    Ok(raw)
}

pub(super) fn save(dir: &Path, text: &str) -> Result<()> {
    ensure!(text.len() <= 8 << 20, "Drafts are limited to 8 MiB.");
    fs::create_dir_all(dir)?;
    let older = drafts(dir)?;
    if let Some(path) = older.first()
        && read(path)? == text
    {
        return Ok(());
    }
    let now: DateTime<Utc> = SystemTime::now().into();
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(text.as_bytes())?;
    let name = format!(
        "{}{:07}.txt",
        now.format("%Y%m%d%H%M%S"),
        now.timestamp_subsec_nanos() / 100
    );
    tmp.persist_noclobber(dir.join(name))?;
    let mut size = text.len() as u64;
    for (index, path) in older.iter().enumerate() {
        size = size.saturating_add(path.metadata()?.len());
        if index >= 7 || size > 16 << 20 {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

pub(super) fn diff(old: &str, next: &str, ja: bool) -> String {
    use std::fmt::Write;
    let mut a = old.split('\n');
    let mut b = next.split('\n');
    let mut line = 1;
    while let Some((x, y)) = a.clone().next().zip(b.clone().next()) {
        if x != y {
            break;
        }
        a.next();
        b.next();
        line += 1;
    }
    while let Some((x, y)) = a.clone().next_back().zip(b.clone().next_back()) {
        if x != y {
            break;
        }
        a.next_back();
        b.next_back();
    }
    let mut out = if ja {
        format!("{line}行目からの変更\n")
    } else {
        format!("Changes from line {line}\n")
    };
    for row in a {
        let _ = writeln!(out, "- {row}");
    }
    for row in b {
        let _ = writeln!(out, "+ {row}");
    }
    out
}

pub(super) fn snapshot(data: &Path, encoded: &str) -> Result<PathBuf> {
    ensure!(encoded.len() <= 512 << 20, "PDF is too large.");
    let bytes = STANDARD.decode(encoded).context("Missing compiled PDF")?;
    ensure!(bytes.starts_with(b"%PDF-"), "Invalid PDF");
    let dir = data.join("pdf-cache").join("view");
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{:X}.pdf", Sha256::digest(&bytes)));
    if !path.try_exists()? {
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
        tmp.write_all(&bytes)?;
        if let Err(err) = tmp.persist_noclobber(&path)
            && !path.is_file()
        {
            return Err(err.into());
        }
    }
    ensure!(path.symlink_metadata()?.is_file(), "Invalid cached PDF");
    let mut removed = 0;
    for entry in fs::read_dir(&dir)?.flatten() {
        let old = entry.path();
        if old != path
            && old.extension().is_some_and(|s| s == "pdf")
            && old
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            && entry.file_type().is_ok_and(|t| t.is_file())
            && entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| {
                t.elapsed()
                    .is_ok_and(|d| d > Duration::from_secs(7 * 86400))
            })
            && fs::remove_file(old).is_ok()
        {
            removed += 1;
            if removed == 12 {
                break;
            }
        }
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exports_never_replace_a_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("table.typ");
        create(&path, &["typ"], b"first")?;
        assert!(create(&path, &["typ"], b"second").is_err());
        assert_eq!(fs::read(path)?, b"first");
        Ok(())
    }
    #[test]
    fn compatible_history_and_retention() -> Result<()> {
        let d = tempfile::tempdir()?;
        let dir = history_dir(d.path(), Path::new("doc.typ"));
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("unrelated.txt"), "untouched")?;
        for i in 0..10 {
            fs::write(dir.join(format!("20250601010203{i:07}.txt")), "one")?;
        }
        save(&dir, "日本語")?;
        save(&dir, "日本語")?;
        let paths = drafts(&dir)?;
        assert_eq!(paths.len(), 8);
        assert_eq!(read(&paths[0])?, "日本語");
        assert_eq!(fs::read_to_string(dir.join("unrelated.txt"))?, "untouched");
        assert!(diff("one\nold\nlast", "one\nnew\nlast", false).contains("- old\n+ new\n"));
        assert!(diff("one", "one\ntwo", true).contains("+ two"));
        Ok(())
    }
    #[test]
    fn snapshot_uses_in_memory_pdf() -> Result<()> {
        let d = tempfile::tempdir()?;
        let bytes = b"%PDF-1.7 example";
        let encoded = STANDARD.encode(bytes);
        let path = snapshot(d.path(), &encoded)?;
        assert_eq!(fs::read(&path)?, bytes);
        assert_eq!(path, snapshot(d.path(), &encoded)?);
        assert!(snapshot(d.path(), "bm90IFBERg==").is_err());
        Ok(())
    }
}
