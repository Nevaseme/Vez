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

/// A citation key may contain path separators. Never interpret those keys as
/// filenames. The editor and CLI use the same convention for a local attachment.
pub fn attachment_name(key: &str) -> Option<String> {
    if key.is_empty()
        || key.len() > 150
        || matches!(key, "." | "..")
        || !key
            .chars()
            .all(|c| c.is_alphanumeric() || "._-".contains(c))
    {
        return None;
    }
    let stem = key.split('.').next()?.to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "COM0" | "LPT0" | "CON" | "AUX" | "NUL" | "PRN"
    ) || ["COM", "LPT"].iter().any(|p| {
        stem.strip_prefix(p)
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    }) {
        return None;
    }
    Some(format!("{key}.pdf"))
}
