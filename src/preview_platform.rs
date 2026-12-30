// SPDX-License-Identifier: GPL-3.0-or-later
//! The preview needs a sibling of the manuscript for relative imports and
//! bundled executables next to the editor. Keep OS-specific behavior here.
use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

pub(super) fn executable(dir: &Path, name: &str) -> PathBuf {
    dir.join(name)
        .with_extension(std::env::consts::EXE_EXTENSION)
}

pub(super) struct QueryFile {
    file: File,
    #[cfg(unix)]
    path: PathBuf,
}

#[cfg(unix)]
impl Drop for QueryFile {
    fn drop(&mut self) {
        use std::os::unix::fs::MetadataExt;
        // A move or save in the workspace may have replaced the directory entry.
        if let (Ok(open), Ok(current)) = (self.file.metadata(), self.path.symlink_metadata())
            && (open.dev(), open.ino()) == (current.dev(), current.ino())
        {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub(super) fn query_file(path: &Path, text: &str) -> io::Result<QueryFile> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const DELETE_ON_CLOSE: u32 = 0x0400_0000;
        const HIDDEN_TEMPORARY: u32 = 0x102;
        options
            .attributes(HIDDEN_TEMPORARY)
            .custom_flags(DELETE_ON_CLOSE);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut guard = QueryFile {
        file: options.open(path)?,
        #[cfg(unix)]
        path: path.to_owned(),
    };
    guard.file.write_all(text.as_bytes())?;
    Ok(guard)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_tool_name() {
        let name = executable(Path::new("tools"), "vez-pdf");
        assert_eq!(
            name.file_name().unwrap(),
            if cfg!(windows) {
                "vez-pdf.exe"
            } else {
                "vez-pdf"
            }
        );
    }

    #[test]
    fn query_does_not_replace_an_existing_file_and_only_lives_for_one_request() {
        let path = std::env::temp_dir().join(format!(".vez-文 {}.tmp", std::process::id()));
        let guard = query_file(&path, "first").unwrap();
        assert!(query_file(&path, "second").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first");
        drop(guard);
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn preserve_replacement_and_restrict_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!(".vez-test-{}.tmp", std::process::id()));
        let guard = query_file(&path, "temporary").unwrap();
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
        std::fs::remove_file(&path).unwrap();
        let mut other = File::create_new(&path).unwrap();
        other.write_all(b"keep").unwrap();
        drop(guard);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep");
        std::fs::remove_file(path).unwrap();
    }
}
