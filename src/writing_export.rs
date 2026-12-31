// SPDX-License-Identifier: GPL-3.0-or-later
//! Only publish the output directory after Tinymist has written usable pages.
use super::compiler;
use anyhow::{Context as _, Result, ensure};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
pub(super) async fn compile(mut cmd: smol::process::Command) -> Result<()> {
    cmd.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn()?;
    let pipe = child.stderr.take().context("Missing diagnostics")?;
    smol::future::or(
        async move {
            let log = compiler::read_limited(pipe, 2 << 20).await?;
            ensure!(
                child.status().await?.success(),
                "Compilation failed. {}",
                String::from_utf8_lossy(&log)
                    .chars()
                    .take(1200)
                    .collect::<String>()
            );
            Ok(())
        },
        async {
            smol::Timer::after(Duration::from_secs(120)).await;
            anyhow::bail!("Compilation timed out")
        },
    )
    .await
}

pub(super) async fn pages(
    binary: &Path,
    root: &Path,
    file: &Path,
    options: &Value,
    parent: &Path,
    ext: &str,
) -> Result<PathBuf> {
    ensure!(matches!(ext, "png" | "svg"), "Unsupported page format.");
    let stage = tempfile::Builder::new()
        .prefix("pages-")
        .tempdir_in(parent)?;
    let mut cmd = compiler::command(binary);
    cmd.arg("compile");
    compiler::options(&mut cmd, root, options)?;
    cmd.arg("--root")
        .arg(root)
        .arg(file)
        .arg(stage.path().join(format!("page-{{0p}}.{ext}")))
        .current_dir(root);
    compile(cmd).await?;
    ensure!(
        std::fs::read_dir(stage.path())?.any(|entry| entry.is_ok_and(|e| e
            .path()
            .extension()
            .is_some_and(|s| s == ext)
            && e.file_type().is_ok_and(|t| t.is_file())
            && e.metadata().is_ok_and(|m| m.len() > 0))),
        "No pages exported"
    );
    anyhow::Ok(stage.keep())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "runs with the bundled Tinymist"]
    fn typed_math_compiles_and_pages_publish_only_on_success() -> Result<()> {
        let exe = PathBuf::from(std::env::var_os("VEZ_TEST_TINYMIST").context("Missing compiler")?);
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let file = root.join("原稿.typ");
        let mut text = String::new();
        for item in [r"\frac{a}{b}", r"\sqrt{x^2+y^2}", r"\int_0^1 x^2 \, dx"] {
            let math = super::super::writing_formula::convert(item, false)?;
            text.push_str(&math);
            text.push_str("\n\n");
        }
        text.push_str("#pagebreak()\nSecond page.");
        std::fs::write(&file, text)?;
        for ext in ["png", "svg"] {
            let folder = smol::block_on(pages(&exe, root, &file, &Value::Null, root, ext))?;
            let pages = std::fs::read_dir(folder)?.collect::<std::io::Result<Vec<_>>>()?;
            assert_eq!(pages.len(), 2);
            for page in pages {
                assert!(page.path().extension().is_some_and(|x| x == ext));
            }
        }
        std::fs::write(&file, "#missing()")?;
        assert!(smol::block_on(pages(&exe, root, &file, &Value::Null, root, "png")).is_err());
        assert_eq!(std::fs::read_dir(root)?.count(), 3);
        Ok(())
    }
}
