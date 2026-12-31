// SPDX-License-Identifier: GPL-3.0-or-later
//! Read the existing Windows installation records without initializing a GUI,
//! checking for updates or modifying the installation.
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Check the Vez installation records.",
    )
}

fn hex(text: &str, width: usize) -> bool {
    text.len() == width
        && text
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn numbers<const N: usize>(text: &str) -> Option<[u32; N]> {
    let mut parts = text.split('.');
    let mut values = [0; N];
    for part in &mut values {
        let value = parts.next()?;
        if value.len() > 5 || !value.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *part = value.parse().ok()?;
    }
    parts.next().is_none().then_some(values)
}

fn tag(text: &str) -> bool {
    let Some((version, revision)) = text.strip_prefix('v').and_then(|s| s.split_once("-r")) else {
        return false;
    };
    numbers::<3>(version).is_some()
        && (1..=17).contains(&revision.len())
        && !revision.starts_with('0')
        && revision.bytes().all(|b| b.is_ascii_digit())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Slot {
    tag: String,
    directory: String,
    manager: String,
    index: String,
    manager_version: Option<String>,
}

impl Slot {
    fn validate(&self) -> io::Result<()> {
        if !tag(&self.tag)
            || !hex(&self.directory, 16)
            || !hex(&self.manager, 64)
            || !hex(&self.index, 64)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    schema: u32,
    install_dir: Option<PathBuf>,
    current: Slot,
    previous: Option<Slot>,
    #[serde(default)]
    use_previous: bool,
    #[serde(default)]
    tabs: bool,
}

impl State {
    fn active(&self) -> io::Result<&Slot> {
        if self.schema != 1 {
            return Err(invalid());
        }
        self.current.validate()?;
        if let Some(previous) = &self.previous {
            previous.validate()?;
        }
        if self.use_previous {
            self.previous.as_ref().ok_or_else(invalid)
        } else {
            Ok(&self.current)
        }
    }
}

#[derive(Deserialize)]
struct Integration {
    profile: Option<String>,
    executable: Option<PathBuf>,
}

pub(crate) struct Launch {
    pub executable: PathBuf,
    pub version: Option<String>,
    pub desktop: Option<(PathBuf, PathBuf)>,
}

// Reject junctions as well as directory and file symlinks on the way to a
// trusted executable or record. Missing files are never silently substituted.
fn plain(path: &Path) -> io::Result<()> {
    for part in path.ancestors() {
        let meta = fs::symlink_metadata(part)?;
        #[cfg(windows)]
        let linked = {
            use std::os::windows::fs::MetadataExt;
            meta.file_attributes()
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                != 0
        };
        #[cfg(not(windows))]
        let linked = meta.is_symlink();
        if linked {
            return Err(invalid());
        }
    }
    Ok(())
}

fn read<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    const LIMIT: u64 = 2 << 20;
    plain(path)?;
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(invalid());
    }
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
        .map_err(|_| invalid())
}

fn local(path: &Path) -> io::Result<()> {
    if !path.is_absolute() || path.file_name().is_none() {
        return Err(invalid());
    }
    #[cfg(windows)]
    {
        let text = path.to_str().ok_or_else(invalid)?;
        let bytes = text.as_bytes();
        if bytes.len() < 4
            || !bytes[0].is_ascii_alphabetic()
            || bytes[1] != b':'
            || text[2..].contains(':')
            || text[3..]
                .split(['\\', '/'])
                .any(|part| part.ends_with([' ', '.']))
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn fixed_editor(path: &Path, root: &Path, recovery: &Path) -> io::Result<()> {
    local(path)?;
    if !path.file_name().unwrap().eq_ignore_ascii_case("Zed.exe") {
        return Err(invalid());
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Storage::FileSystem::GetDriveTypeW, System::WindowsProgramming::DRIVE_FIXED,
        };
        let drive = [path.as_os_str().as_encoded_bytes()[0] as u16, 58, 92, 0];
        // SAFETY: local() requires an ASCII drive letter. The path is NUL-terminated.
        if unsafe { GetDriveTypeW(drive.as_ptr()) } != DRIVE_FIXED {
            return Err(invalid());
        }
    }
    plain(path)?;
    let actual = path.canonicalize()?;
    #[cfg(feature = "fixture")]
    if !actual.starts_with(root.parent().ok_or_else(invalid)?.canonicalize()?) {
        return Err(invalid());
    }
    for protected in [root, recovery] {
        if protected.try_exists()? && actual.starts_with(protected.canonicalize()?) {
            return Err(invalid());
        }
    }
    Ok(())
}

fn desktop(root: &Path, app: &Path) -> io::Result<(PathBuf, PathBuf)> {
    let mut recovery = root.as_os_str().to_owned();
    recovery.push("Recovery");
    let recovery = PathBuf::from(recovery);
    let record = recovery.join("integration.json");
    let marker = root.join("integration.json");
    let meta: Integration = if record.try_exists()? {
        read(&record)?
    } else if marker.try_exists()? {
        read(&marker)?
    } else {
        return Ok((app.join("Zed.exe"), root.join("data")));
    };
    let profile = match meta.profile.as_deref() {
        None | Some("") => root.join("data"),
        Some(key) if hex(key, 32) => root.join("profiles").join(key),
        _ => return Err(invalid()),
    };
    let editor = if let Some(editor) = meta.executable.filter(|p| !p.as_os_str().is_empty()) {
        fixed_editor(&editor, root, &recovery)?;
        editor
    } else {
        #[cfg(feature = "fixture")]
        let base = {
            let mut base = root.as_os_str().to_owned();
            base.push(".official");
            PathBuf::from(base)
        };
        #[cfg(not(feature = "fixture"))]
        let base = root.parent().ok_or_else(invalid)?.to_owned();
        base.join("Programs").join("Zed").join("Zed.exe")
    };
    Ok((editor, profile))
}

pub(crate) fn resolve(root: &Path, shell: &Path, wants_desktop: bool) -> io::Result<Launch> {
    local(root)?;
    let state: State = read(&root.join("state.json"))?;
    let slot = state.active()?;
    let install = state
        .install_dir
        .as_deref()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(root);
    local(install)?;
    let expected = install.join("bin").join("vez.exe");
    plain(&expected)?;
    if expected.canonicalize()? != shell.canonicalize()? {
        return Err(invalid());
    }
    let manager = install.join("Zed-Typst-Manager.exe");
    plain(&manager)?;
    if !manager.is_file() {
        return Err(invalid());
    }
    let version = match slot.manager_version.as_deref() {
        Some("") | None => None,
        Some(text) => Some(numbers::<4>(text).ok_or_else(invalid)?),
    };
    let Some([3, major, minor, patch]) = version.filter(|v| *v >= [3, 0, 3, 13]) else {
        // The pre-Rust CLI lives inside the legacy managed writing tools.
        // Only the installed controller can resolve those older entry points.
        return Ok(Launch {
            executable: manager,
            version: None,
            desktop: None,
        });
    };
    let app = install.join("versions").join(&slot.directory).join("app");
    let executable = app.join("vez.exe");
    plain(&executable)?;
    if !executable.is_file() {
        return Err(invalid());
    }
    let desktop = (state.tabs && wants_desktop)
        .then(|| desktop(root, &app))
        .transpose()?;
    Ok(Launch {
        executable,
        version: Some(format!("{major}.{minor}.{patch}")),
        desktop,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn state() -> serde_json::Value {
        json!({"schema":1,"tabs":true,"current":{
            "directory":"a0123456789bcdef","tag":"v1.33.0-r123",
            "manager":"f".repeat(64),"index":"a".repeat(64),"managerVersion":"3.0.3.17"
        }})
    }

    #[test]
    fn slot_requires_the_original_tag_and_hash_formats() {
        assert!(tag("v1.0.3-r99999999999999999"));
        for bad in [
            "v1.2.3-r0",
            "v1.2.3-r01",
            "v1.2.3-r+1",
            "v1.2.3-r2/other",
            "v1.2-r3",
            "v1.2.3-r1\n",
        ] {
            assert!(!tag(bad), "{bad}");
        }
        for (field, bad) in [
            ("directory", "../bad"),
            ("directory", "A0123456789bcdef"),
            ("index", "0"),
            ("manager", ""),
        ] {
            let mut data = state();
            data["current"][field] = json!(bad);
            assert!(
                serde_json::from_value::<State>(data)
                    .unwrap()
                    .active()
                    .is_err()
            );
        }
    }

    #[test]
    fn rollback_validates_both_records() {
        let mut value = state();
        value["usePrevious"] = json!(true);
        assert!(
            serde_json::from_value::<State>(value.clone())
                .unwrap()
                .active()
                .is_err()
        );
        value["previous"] = value["current"].clone();
        value["previous"]["directory"] = json!("feedcab012345678");
        let s: State = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(s.active().unwrap().directory, "feedcab012345678");
        value["current"]["index"] = json!("bad");
        assert!(
            serde_json::from_value::<State>(value)
                .unwrap()
                .active()
                .is_err()
        );
    }
}
