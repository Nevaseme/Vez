// SPDX-License-Identifier: GPL-3.0-or-later
//! The preview needs a sibling of the manuscript for relative imports and
//! bundled executables next to the editor. Keep OS-specific behavior here.
#[cfg(windows)]
use serde_json::Value;
use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

fn executable(dir: &Path, name: &str) -> PathBuf {
    dir.join(name)
        .with_extension(std::env::consts::EXE_EXTENSION)
}

#[cfg(not(windows))]
pub(super) fn integrated_paths() -> Option<&'static (PathBuf, PathBuf)> {
    None
}

// Only program files move. Profiles and the restore record stay per user.
#[cfg(windows)]
pub(super) fn program_dir(root: &std::path::Path) -> PathBuf {
    let custom = std::fs::read(root.join("state.json"))
        .or_else(|_| {
            std::fs::read(
                root.with_file_name("ZedTypstRecovery")
                    .join("integration.json"),
            )
        })
        .ok()
        .and_then(|data| serde_json::from_slice::<Value>(&data).ok())
        .and_then(|state| state.get("installDir")?.as_str().map(PathBuf::from));
    custom
        .filter(|dir| {
            matches!(dir.components().next(), Some(std::path::Component::Prefix(p))
            if matches!(p.kind(), std::path::Prefix::Disk(_)))
                && dir.is_absolute()
                && dir.file_name().is_some()
                && !dir
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
        })
        .unwrap_or_else(|| root.to_owned())
}

// The executable, tools and profile must refer to a single integration record.
#[cfg(windows)]
pub(super) fn integrated_paths() -> Option<&'static (PathBuf, PathBuf)> {
    static SLOT: std::sync::OnceLock<Option<(PathBuf, PathBuf)>> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| {
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        let root = local.join("ZedTypst");
        // Keep the official profile isolated even if Manager was removed.
        let bytes = std::fs::read(root.join("integration.json"))
            .or_else(|_| std::fs::read(local.join("ZedTypstRecovery").join("integration.json")))
            .ok()?;
        let config: Value = serde_json::from_slice(&bytes).ok()?;
        let expected = config
            .get("executable")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| local.join("Programs").join("Zed").join("Zed.exe"));
        if !std::env::current_exe()
            .ok()?
            .as_os_str()
            .eq_ignore_ascii_case(expected.as_os_str())
        {
            return None;
        }
        let slot = config.get("slot")?.as_str()?;
        if slot.len() != 16 || !slot.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let profile = match config.get("profile").and_then(Value::as_str) {
            Some(id) if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) => {
                root.join("profiles").join(id)
            }
            _ => root.join("data"), // Legacy and repaired installations.
        };
        Some((program_dir(&root).join("versions").join(slot), profile))
    })
    .as_ref()
}

pub(super) fn integrated_slot() -> Option<PathBuf> {
    integrated_paths().map(|p| p.0.clone())
}

// Resolve only packaged tools. Never use PATH or the manuscript directory.
fn app_dir() -> io::Result<&'static Path> {
    static APP: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    if let Some(dir) = APP.get() {
        return Ok(dir);
    }
    let dir = if let Some(slot) = integrated_slot() {
        slot.join("app")
    } else {
        std::env::current_exe()?
            .parent()
            .ok_or_else(|| io::Error::other("Missing application directory"))?
            .to_owned()
    };
    Ok(APP.get_or_init(|| dir))
}

pub(super) fn helper(name: &str) -> io::Result<PathBuf> {
    Ok(executable(app_dir()?, name))
}

fn compiler_in(app: &Path) -> io::Result<PathBuf> {
    let slot = app
        .parent()
        .ok_or_else(|| io::Error::other("Missing Vez runtime"))?;
    #[cfg(target_os = "linux")]
    if app.ends_with("bin") && slot.join("share/vez/desktop.json").is_file() {
        return Ok(executable(app, "tinymist"));
    }
    // In a signed macOS bundle both binaries live in Contents/MacOS.
    #[cfg(target_os = "macos")]
    if app.ends_with("MacOS") && slot.ends_with("Contents") {
        return Ok(executable(app, "tinymist"));
    }
    Ok(executable(&slot.join("runtime"), "tinymist"))
}

pub(super) fn tinymist() -> io::Result<PathBuf> {
    compiler_in(app_dir()?)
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
        let runtime = compiler_in(Path::new("version/app")).unwrap();
        assert_eq!(
            runtime,
            executable(Path::new("version/runtime"), "tinymist")
        );
        #[cfg(target_os = "macos")]
        assert_eq!(
            compiler_in(Path::new("Vez.app/Contents/MacOS")).unwrap(),
            Path::new("Vez.app/Contents/MacOS/tinymist")
        );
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
