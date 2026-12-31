// SPDX-License-Identifier: GPL-3.0-or-later
//! Fingerprint explicit font directories only. Never enumerate system fonts.
use anyhow::{Context as _, Result, ensure};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use std::{
    fs::{self, File},
    io::Read as _,
    path::Path,
};

const MAX_BYTES: u64 = 512 << 20;
const MAX_ENTRIES: usize = 32_768;
const MAX_DEPTH: usize = 32;

fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    if std::os::windows::fs::MetadataExt::file_attributes(meta) & 0x400 != 0 {
        return true; // Includes junctions.
    }
    meta.is_symlink()
}

fn font(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            ["ttf", "ttc", "otf", "otc"]
                .iter()
                .any(|f| ext.eq_ignore_ascii_case(f))
        })
}

// Keep a single budget across all directories, including overlapping searches.
struct Budget {
    entries: usize,
    bytes: u64,
}

impl Budget {
    fn hash_file(&mut self, path: &Path) -> Result<[u8; 32]> {
        let mut file = File::open(path)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && !link(&meta),
            "Expected a regular font file"
        );
        let size = meta.len();
        self.bytes = self
            .bytes
            .checked_sub(size)
            .context("Explicit fonts exceed 512 MiB")?;
        let mut hash = Sha256::new();
        let mut buf = [0; 32 * 1024];
        let mut input = file.by_ref().take(size + 1);
        let mut read = 0;
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            read += n as u64;
            hash.update(&buf[..n]);
        }
        ensure!(read == size, "Font changed during inspection");
        Ok(hash.finalize().into())
    }

    fn directory(&mut self, base: &Path) -> Result<String> {
        let meta = base.symlink_metadata()?;
        ensure!(
            meta.is_dir() && !link(&meta),
            "Expected a plain font directory"
        );
        let mut pending = vec![(base.to_owned(), 0)];
        let mut files = Vec::new();
        while let Some((dir, depth)) = pending.pop() {
            ensure!(depth <= MAX_DEPTH, "Font directory nesting exceeds 32");
            for entry in fs::read_dir(dir)? {
                self.entries = self
                    .entries
                    .checked_sub(1)
                    .context("Too many font directory entries")?;
                let entry = entry?;
                let meta = entry.metadata()?;
                if link(&meta) {
                    continue;
                }
                let path = entry.path();
                if meta.is_dir() {
                    pending.push((path, depth + 1));
                } else if meta.is_file() && font(&path) {
                    let relative = path
                        .strip_prefix(base)?
                        .to_str()
                        .context("Non-Unicode font name")?;
                    #[cfg(unix)]
                    ensure!(!relative.contains('\\'), "Ambiguous font name");
                    files.push((relative.replace('\\', "/"), self.hash_file(&path)?));
                }
            }
        }
        // Sort the UTF-8 names, independent of native directory ordering and
        // absolute checkout location. Length-prefix names to frame each entry.
        files.sort_unstable();
        let mut hash = Sha256::new();
        for (name, digest) in files {
            hash.update((name.len() as u64).to_le_bytes());
            hash.update(name.as_bytes());
            hash.update(digest);
        }
        Ok(format!("{:x}", hash.finalize()))
    }
}

/// One digest per directory in font search order, including empty directories.
pub fn fingerprint(root: &Path, fonts: &Value) -> Result<Value> {
    let paths = fonts
        .as_array()
        .context("Expected a list of font directories")?;
    ensure!(paths.len() <= 128, "Too many explicit font directories");
    let mut budget = Budget {
        entries: MAX_ENTRIES,
        bytes: MAX_BYTES,
    };
    let mut hashes = Vec::with_capacity(paths.len());
    for value in paths {
        let path = value
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .context("Invalid font path")?;
        hashes.push(Value::String(budget.directory(&root.join(path))?));
    }
    Ok(Value::Array(hashes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn portable_hash_tracks_names_content_and_directory_order() -> Result<()> {
        let project = tempfile::tempdir()?;
        let root = project.path();
        for dir in ["a", "b"] {
            fs::create_dir_all(root.join(dir).join("sub"))?;
            fs::write(root.join(dir).join("sub/字.TTC"), b"first")?;
            fs::write(root.join(dir).join("math.otf"), b"second")?;
        }
        fs::write(root.join("a/notes.txt"), b"ignored")?;
        let read = || fingerprint(root, &json!(["a", root.join("b")]));
        let initial = read()?;
        assert_eq!(initial[0], initial[1]);
        assert_eq!(initial[0].as_str().unwrap().len(), 64);
        fs::write(root.join("a/sub/字.TTC"), b"other")?;
        let changed = read()?;
        assert_ne!(changed[0], initial[0]);
        assert_eq!(changed[1], initial[1]);
        fs::rename(root.join("a/math.otf"), root.join("a/text.otf"))?;
        assert_ne!(read()?[0], changed[0]);
        assert_eq!(fingerprint(root, &json!(["b", "a"]))?[1], read()?[0]);
        Ok(())
    }

    #[test]
    fn empty_paths_links_and_bounds() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        assert_eq!(fingerprint(&root.join("absent"), &json!([]))?, json!([]));
        assert!(fingerprint(root, &json!(["absent"])).is_err());
        fs::create_dir(root.join("fonts"))?;
        let empty = fingerprint(root, &json!(["fonts"]))?;
        let file = root.join("a.ttf");
        fs::write(&file, b"font")?;
        assert!(fingerprint(root, &json!(["a.ttf"])).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&file, root.join("fonts/link.ttf"))?;
            std::os::unix::fs::symlink(root, root.join("fonts/loop"))?;
        }
        assert_eq!(fingerprint(root, &json!(["fonts"]))?, empty);
        let mut tiny = Budget {
            entries: 3,
            bytes: 3,
        };
        assert!(tiny.hash_file(&file).is_err());
        let mut none = Budget {
            entries: 0,
            bytes: MAX_BYTES,
        };
        assert!(none.directory(root).is_err());
        Ok(())
    }
}
