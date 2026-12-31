// SPDX-License-Identifier: GPL-3.0-or-later
//! Shared path rules for editor and standalone project snapshots.
use std::path::{Component, Path, PathBuf};

pub fn target(base: &Path, parent: &Path, raw: &str) -> Option<PathBuf> {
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
