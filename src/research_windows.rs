// SPDX-License-Identifier: GPL-3.0-or-later
//! Windows CPython discovery and optional private runtime. Do not search the
//! current project or PATH. Package selection and execution are shared.
use super::preview_root;
use anyhow::{Context as _, Result, ensure};
use sha2::{Digest as _, Sha256};
use std::{
    env, fs,
    io::{self, Cursor},
    path::{Path, PathBuf},
};

pub const URL: &str = "https://www.python.org/ftp/python/3.14.11/python-3.14.11-embed-amd64.zip";
pub const SIZE: u64 = 12_663_205;
const DIGEST: &str = "52b9775fe08eb7344068fb2ea161482cd78fdccbbe921603271cd60aaaec5964";
const RELEASE: &str = "python-3.14.11-amd64";

fn base() -> Result<PathBuf> {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .context("Missing local application data directory.")
}

fn runtime(root: &Path) -> Option<PathBuf> {
    let folder = root.join("Vez/Research").join(RELEASE);
    let exe = folder.join("python.exe");
    let mark = folder.join(".vez-runtime");
    (exe.is_file()
        && preview_root::plain(root, &exe)
        && preview_root::plain(root, &mark)
        && mark.metadata().is_ok_and(|m| m.len() == 64)
        && fs::read_to_string(mark).is_ok_and(|content| content == DIGEST))
    .then_some(exe)
}

pub fn installed() -> Result<Option<PathBuf>> {
    let root = base()?;
    if let Some(exe) = runtime(&root) {
        return Ok(Some(exe));
    }
    let legacy = root
        .join("Vez/Research/lib-python")
        .join(format!("v-{}", &DIGEST[..16]));
    let exe = legacy.join("python.exe");
    if exe.is_file() && legacy.join(".vez-files").is_file() && preview_root::plain(&root, &exe) {
        return Ok(Some(exe));
    }
    let program_files = env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    for minor in [14, 13, 12] {
        let standard = format!("Python3{minor}/python.exe");
        let per_user = root.join("Programs/Python").join(&standard);
        let managed = root.join(format!("Python/pythoncore-3.{minor}-64/python.exe"));
        for exe in [
            Some(per_user),
            Some(managed),
            program_files.as_ref().map(|p| p.join(&standard)),
        ]
        .into_iter()
        .flatten()
        {
            if exe.is_file() {
                return Ok(Some(exe));
            }
        }
    }
    Ok(None)
}

pub fn install(bytes: &[u8]) -> Result<()> {
    unpack(&base()?, bytes)
}

fn unpack(root: &Path, bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.len() as u64 == SIZE && format!("{:x}", Sha256::digest(bytes)) == DIGEST,
        "Unexpected Python distribution."
    );
    if runtime(root).is_some() {
        return Ok(());
    }
    let mut home = root.to_owned();
    for name in ["Vez", "Research"] {
        home.push(name);
        if !home.try_exists()? {
            fs::create_dir(&home)?;
        }
        ensure!(
            preview_root::plain(root, &home) && home.is_dir(),
            "Unexpected runtime location."
        );
    }
    let output = home.join(RELEASE);
    ensure!(
        !output.try_exists()?,
        "Existing Python runtime is incomplete."
    );
    let tmp = tempfile::Builder::new()
        .prefix(".python-")
        .tempdir_in(&home)?;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut remaining = 24_545_714u64;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let path = entry.enclosed_name().context("Unexpected runtime path.")?;
        ensure!(
            entry.is_file()
                && !entry.is_symlink()
                && path.file_name() == Some(path.as_os_str())
                && !entry.name()?.contains(':'),
            "Unexpected runtime file."
        );
        remaining = remaining
            .checked_sub(entry.size())
            .context("Unexpected Python size.")?;
        let mut file = fs::File::create_new(tmp.path().join(path))?;
        ensure!(
            io::copy(&mut entry, &mut file)? == entry.size(),
            "Incomplete runtime file."
        );
    }
    ensure!(
        remaining == 0 && tmp.path().join("python.exe").is_file(),
        "Incomplete Python distribution."
    );
    fs::write(tmp.path().join(".vez-runtime"), DIGEST)?;
    fs::rename(tmp.path(), output)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn untrusted_archives_cannot_create_an_executable() -> Result<()> {
        let base = tempfile::tempdir()?;
        assert!(unpack(base.path(), b"123").is_err());
        assert_eq!(fs::read_dir(base.path())?.count(), 0);
        assert!(runtime(base.path()).is_none());
        Ok(())
    }

    #[test]
    fn embedded_interpreter_uses_the_shared_worker_when_supplied() -> Result<()> {
        let Some(file) = env::var_os("VEZ_TEST_EMBEDDED_PYTHON") else {
            return Ok(());
        };
        let base = tempfile::tempdir()?;
        let bytes = fs::read(file)?;
        unpack(base.path(), &bytes)?;
        unpack(base.path(), &bytes)?;
        let exe = runtime(base.path()).context("Missing interpreter")?;
        let script = include_str!("../tools/research/portable.py");
        let pins = include_str!("../tools/research/portable.tsv");
        let mut cmd = super::super::compiler::command(&exe);
        cmd.env("LOCALAPPDATA", base.path());
        let state = smol::block_on(super::super::research::invoke(
            cmd,
            &exe,
            script,
            pins,
            "plots",
            "status",
            &serde_json::Value::Null,
        ))?;
        assert_eq!(state["ready"], false);
        assert!(state["packages"].as_str().unwrap().contains("numpy"));
        Ok(())
    }
}
