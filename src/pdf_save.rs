// SPDX-License-Identifier: GPL-3.0-or-later
//! Publication stays in the editor. The isolated worker can only create a
//! staging file and must exit successfully after checking the saved document.
use super::compiler;
use anyhow::{Context as _, Result, ensure};
use smol::io::AsyncWriteExt as _;
use std::{
    fs::{self, File},
    path::{Component, Path, PathBuf},
    process::Stdio,
    time::{Duration, UNIX_EPOCH},
};

pub type Stamp = (u64, u128);
pub fn stamp(path: &Path) -> Option<Stamp> {
    let meta = path.metadata().ok()?;
    Some((
        meta.len(),
        meta.modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos(),
    ))
}

fn local(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if !matches!(path.components().next(),Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        {
            return false;
        }
    }
    path.is_absolute()
        && path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
        && !path.components().any(|c| matches!(c, Component::ParentDir))
}

fn check(source: &Path, copy: Option<&Path>, expected: Stamp) -> Result<()> {
    ensure!(
        local(source) && stamp(source) == Some(expected),
        "PDF changed on disk. Reload it before saving."
    );
    if let Some(dest) = copy {
        ensure!(
            local(dest) && !dest.try_exists()?,
            "Choose a new local .pdf filename."
        );
    } else {
        let meta = source.symlink_metadata()?;
        let name = source.with_extension("typ");
        let typ = name.file_name().context("Missing PDF file name")?;
        let protected = source.components().any(|c| {
            let c = c.as_os_str();
            c.eq_ignore_ascii_case("target") || c.eq_ignore_ascii_case("pdf-cache")
        });
        let warning = "Use Save a copy for generated, linked or read-only PDFs.";
        ensure!(
            !protected && meta.is_file() && !meta.permissions().readonly(),
            "{warning}"
        );
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(meta.file_attributes() & 0x400 == 0, "{warning}");
        }
        for parent in source.ancestors().skip(1).take(12) {
            ensure!(!parent.join(typ).try_exists()?, "{warning}");
        }
    }
    Ok(())
}

pub struct Receipt {
    pub backup: Option<PathBuf>,
    pub stamp: Stamp,
}

fn publish(
    source: &Path,
    copy: Option<&Path>,
    expected: Stamp,
    staged: PathBuf,
) -> Result<Receipt> {
    check(source, copy, expected)?;
    let output = stamp(&staged).context("Missing worker output")?;
    ensure!(
        staged.symlink_metadata()?.is_file() && output.0 >= 5,
        "Invalid worker output"
    );
    let staged = tempfile::TempPath::try_from_path(staged)?;
    let backup = if let Some(dest) = copy {
        staged.persist_noclobber(dest)?;
        None
    } else {
        let parent = source.parent().context("Missing source directory")?;
        let mut backup = tempfile::Builder::new()
            .prefix("Vez-")
            .suffix(".pdf.bak")
            .tempfile_in(parent)?;
        let mut original = File::open(source)?;
        ensure!(
            std::io::copy(&mut original, &mut backup)? == expected.0,
            "PDF changed during backup"
        );
        backup.as_file().sync_all()?;
        fs::set_permissions(&staged, original.metadata()?.permissions())?;
        drop(original);
        check(source, None, expected)?;
        let (_, path) = backup.keep()?;
        staged
            .persist(source)
            .with_context(|| format!("Cannot replace PDF. Backup: {}", path.display()))?;
        Some(path)
    };
    Ok(Receipt {
        backup,
        stamp: output,
    })
}

pub async fn save(
    worker: &Path,
    source: &Path,
    copy: Option<&Path>,
    expected: Stamp,
    request: serde_json::Value,
) -> Result<Receipt> {
    check(source, copy, expected)?;
    let parent = copy
        .unwrap_or(source)
        .parent()
        .context("Missing output directory")?;
    let staging = tempfile::Builder::new()
        .prefix(".vez-")
        .tempdir_in(parent)?;
    let output = staging.path().join("annotations.pdf");
    let data = serde_json::to_vec(&request)?;
    let work = async {
        let mut child = compiler::command(worker)
            .current_dir(worker.parent().context("Missing PDF worker directory")?)
            .args([Path::new("pdf-annotate"), source, &output])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let mut input = child.stdin.take().context("Missing PDF input pipe")?;
        let errors = child.stderr.take().context("Missing PDF error pipe")?;
        let (sent, log) = smol::future::zip(
            async move {
                input.write_all(&data).await?;
                input.flush().await
            },
            compiler::read_limited(errors, 64 << 10),
        )
        .await;
        let log = log?;
        ensure!(
            child.status().await?.success(),
            "PDF save failed. {}",
            String::from_utf8_lossy(&log).trim()
        );
        sent?;
        anyhow::Ok(())
    };
    smol::future::or(work, async {
        smol::Timer::after(Duration::from_secs(90)).await;
        anyhow::bail!("PDF annotation save timed out")
    })
    .await?;
    publish(source, copy, expected, output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_save_preserves_original_and_rejects_other_outputs() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("original.pdf");
        let staging = dir.path().join("stage.pdf");
        let copy = dir.path().join("copy.pdf");
        fs::write(&source, b"original")?;
        fs::write(&staging, b"annotated")?;
        let old = stamp(&source).unwrap();
        let saved = publish(&source, Some(&copy), old, staging.clone())?;
        assert!(saved.backup.is_none());
        assert_eq!(fs::read(&source)?, b"original");
        assert_eq!(fs::read(&copy)?, b"annotated");
        assert!(check(&source, Some(&copy), old).is_err());
        assert!(check(&source, Some(&source), old).is_err());
        fs::write(&staging, b"new result")?;
        let saved = publish(&source, None, old, staging)?;
        assert_eq!(fs::read(saved.backup.unwrap())?, b"original");
        assert_eq!(fs::read(&source)?, b"new result");
        assert_eq!(stamp(&source), Some(saved.stamp));
        assert!(check(&source, None, old).is_err());
        Ok(())
    }
    #[test]
    fn blocks_generated_documents_and_changes_after_verification() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let pdf = dir.path().join("out/paper.pdf");
        fs::create_dir(pdf.parent().unwrap())?;
        fs::write(&pdf, b"original")?;
        let stamp = stamp(&pdf).unwrap();
        fs::write(dir.path().join("paper.typ"), "= Paper")?;
        assert!(check(&pdf, None, stamp).is_err());
        let copy = dir.path().join("copy.pdf");
        check(&pdf, Some(&copy), stamp)?;
        let staged = dir.path().join("stage.pdf");
        fs::write(&staged, b"annotated")?;
        fs::write(&pdf, b"external change")?;
        assert!(publish(&pdf, Some(&copy), stamp, staged).is_err());
        assert!(!copy.exists());
        assert_eq!(fs::read(&pdf)?, b"external change");
        Ok(())
    }
}
