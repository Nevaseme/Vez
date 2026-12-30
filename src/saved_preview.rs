// SPDX-License-Identifier: GPL-3.0-or-later
//! Saved files only. Compiling a page never opens the editor's unsaved
//! buffers or writes next to the user's PDF.
use super::{compiler, preview_root};
use anyhow::{Context as _, Result, ensure};
use serde_json::Value;
use smol::future;
use std::{
    collections::{BTreeSet, VecDeque},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

pub(super) struct Output {
    pub path: PathBuf,
    pub page: Option<(u32, u32)>,
    // Each result owns its directory, including on cancellation or failure.
    _dir: tempfile::TempDir,
}

#[derive(Default)]
pub(super) struct PageCache {
    revision: Option<u64>,
    files: VecDeque<Arc<Output>>,
}

// Keep only paths to a few previous PNGs, never their decoded images.
// Skip reuse if the dependency graph is dynamic or expensive to inspect.
fn revision(root: &Path, source: &Path, options: &Value) -> Option<u64> {
    let mut hash = DefaultHasher::new();
    options.hash(&mut hash);
    root.hash(&mut hash);
    let mut pending = BTreeSet::from([source.to_owned()]);
    let mut seen = BTreeSet::new();
    let mut left = 1024 * 1024_u64;
    let mut text = String::new();
    while let Some(path) = pending.pop_first() {
        if !seen.insert(path.clone()) {
            continue;
        }
        if seen.len() > 64 || !preview_root::plain(root, &path) {
            return None;
        }
        let info = fs::metadata(&path).ok()?;
        if !info.is_file() || info.len() > left {
            return None;
        }
        let file = fs::File::open(&path).ok()?;
        text.clear();
        file.take(left + 1).read_to_string(&mut text).ok()?;
        left = left.checked_sub(text.len() as u64)?;
        path.hash(&mut hash);
        text.hash(&mut hash);
        if !preview_root::static_sources(&text, root, path.parent()?, &mut pending) {
            return None;
        }
    }
    Some(hash.finish())
}

impl PageCache {
    pub async fn page(
        &mut self,
        binary: &Path,
        root: &Path,
        file: &Path,
        options: &Value,
        index: u32,
        force: bool,
    ) -> Result<Arc<Output>> {
        ensure!(index > 0, "Invalid page number");
        let key = revision(root, file, options);
        if force || key.is_none() || self.revision != key {
            self.files.clear();
            self.revision = key;
        }
        if let Some(hit) = self
            .files
            .iter()
            .find(|p| p.page.is_some_and(|(n, _)| n == index) && p.path.is_file())
        {
            return Ok(hit.clone());
        }
        let mut result = compile(binary, root, file, root, options, Some(index)).await?;
        if result.is_none() && index > 1 {
            // The document may have shrunk since the last save.
            result = compile(binary, root, file, root, options, Some(1)).await?;
        }
        let output = Arc::new(result.context("Page not found")?);
        if key.is_some() && key == revision(root, file, options) {
            if self.files.len() == 4 {
                self.files.pop_front();
            }
            self.files.push_back(output.clone());
        }
        Ok(output)
    }
}

pub(super) async fn figure_frames(
    binary: &Path,
    helper: &Path,
    options: &Value,
    marked: String,
    token: &str,
) -> Result<Vec<[f32; 8]>> {
    use super::preview_platform;
    ensure!(
        !token.is_empty() && token.len() <= 64 && token.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid figure request"
    );
    let file = std::path::Path::new(options["file"].as_str().context("Missing document")?);
    let root = std::path::Path::new(options["root"].as_str().context("Missing project")?);
    ensure!(preview_root::plain(root, file), "Choose a local document.");
    let input = file.with_file_name(format!(".vez-layout-{token}.typ"));
    let source = preview_platform::query_file(&input, &marked)?;
    drop(marked);
    let output = pdf(binary, root, &input, &options["compiler"]).await?;
    drop(source);
    let mut child = compiler::command(helper)
        .arg("pdf-worker")
        .arg(&output.path)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let query = async {
        use smol::io::AsyncWriteExt as _;
        let mut stream = child.stdin.take().context("Missing request pipe")?;
        stream.write_all(&[6, 0, 0, 0, 0, 0, 0, 0, 0]).await?;
        stream
            .write_all(&(token.len() as u32).to_le_bytes())
            .await?;
        stream.write_all(token.as_bytes()).await?;
        stream.flush().await?;
        drop(stream);
        let reply =
            compiler::read_limited(child.stdout.take().context("Missing reply pipe")?, 2 << 20)
                .await?;
        ensure!(
            child.status().await?.success()
                && reply.len() >= 4
                && reply[..4] == ((reply.len() - 4) as u32).to_le_bytes(),
            "Could not read figure bounds"
        );
        anyhow::Ok(serde_json::from_slice::<Vec<[f32; 8]>>(&reply[4..])?)
    };
    smol::future::or(query, async {
        smol::Timer::after(std::time::Duration::from_secs(45)).await;
        anyhow::bail!("Measuring the figures timed out.")
    })
    .await
}

pub(super) async fn pdf(
    binary: &Path,
    root: &Path,
    file: &Path,
    options: &Value,
) -> Result<Arc<Output>> {
    Ok(Arc::new(
        compile(binary, root, file, root, options, None)
            .await?
            .context("Missing PDF")?,
    ))
}

pub(super) async fn draft_pdf(
    binary: &Path,
    dir: &Path,
    file: &Path,
    original: &Path,
    options: &Value,
) -> Result<Arc<Output>> {
    Ok(Arc::new(
        compile(binary, dir, file, original, options, None)
            .await?
            .context("Missing PDF")?,
    ))
}

async fn compile(
    binary: &Path,
    root: &Path,
    file: &Path,
    font_root: &Path,
    options: &Value,
    page: Option<u32>,
) -> Result<Option<Output>> {
    ensure!(
        root.is_absolute()
            && file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("typ"))
            && preview_root::plain(root, file)
            && file.is_file(),
        "Select a local Typst file inside the project."
    );
    let dir = tempfile::tempdir()?;
    let output = dir.path().join(if page.is_some() {
        "page-{p}-{t}.png"
    } else {
        "preview.pdf"
    });
    let mut cmd = compiler::command(binary);
    cmd.arg("compile");
    compiler::options(&mut cmd, font_root, options)?;
    if let Some(number) = page {
        cmd.args(["--ppi", "132", "--pages"])
            .arg(number.to_string());
    }
    let mut child = cmd
        .arg("--root")
        .arg(root)
        .arg(file)
        .arg(&output)
        .current_dir(binary.parent().context("Missing runtime")?)
        .stdout(Stdio::null())
        .spawn()?;
    let stderr = child
        .stderr
        .take()
        .context("Missing compiler diagnostics")?;
    future::or(
        async {
            let log = compiler::read_limited(stderr, 8 << 20).await?;
            let status = child.status().await?;
            if !status.success() {
                let message = String::from_utf8_lossy(&log);
                ensure!(
                    !message.trim().is_empty(),
                    "Tinymist could not compile the saved document."
                );
                anyhow::bail!("{}", message.trim().chars().take(2048).collect::<String>());
            }
            anyhow::Ok(())
        },
        async {
            smol::Timer::after(Duration::from_secs(120)).await;
            anyhow::bail!("Tinymist timed out.")
        },
    )
    .await?;
    let (path, page) = if let Some(number) = page {
        let mut result = None;
        for entry in fs::read_dir(dir.path())? {
            let path = entry?.path();
            if let Some((n, total)) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|s| s.strip_prefix("page-"))
                .and_then(|s| s.strip_suffix(".png"))
                .and_then(|s| s.split_once('-'))
            {
                let total = total.parse::<u32>()?;
                ensure!(
                    result.is_none() && n.parse::<u32>()? == number && number <= total,
                    "Invalid preview page"
                );
                result = Some((path, Some((number, total))));
            }
        }
        let Some(rendered) = result else {
            return Ok(None);
        };
        rendered
    } else {
        (output, None)
    };
    let signature: &[u8] = if page.is_some() {
        b"\x89PNG\r\n\x1a\n"
    } else {
        b"%PDF-"
    };
    let mut header = [0; 8];
    fs::File::open(&path)?.read_exact(&mut header)?;
    ensure!(header.starts_with(signature), "Invalid preview output");
    Ok(Some(Output {
        path,
        page,
        _dir: dir,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_static_local_dependencies_are_reusable() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let main = root.join("a.typ");
        let second = root.join("章.typ");
        let key = || revision(root, &main, &Value::Null);
        fs::write(&main, "#include \"章.typ\"")?;
        assert_eq!(key(), None);
        fs::write(&second, "One")?;
        let original = key().unwrap();
        fs::write(&second, "Two")?;
        assert_ne!(key(), Some(original));
        fs::write(&second, "#let n = 5\nRead the image and csv file. #n")?;
        assert!(key().is_some());
        for other in [
            "#let load = read",
            "#let x = sys",
            "#let x = std.at(name)",
            "#datetime.today()",
            "#include filename",
            "#image(\"a.png\")",
            "#import \"sub.typ\": *",
            "#read(input)",
            "#include \"../out.typ\"",
        ] {
            fs::write(&second, other)?;
            assert_eq!(key(), None);
        }
        assert!(!preview_root::plain(root, &root.join("x/../a.typ")));
        Ok(())
    }

    #[test]
    #[ignore = "runs with the bundled Tinymist"]
    fn figure_measurement_uses_a_private_sibling() -> Result<()> {
        let exe = PathBuf::from(std::env::var_os("VEZ_TEST_TINYMIST").context("Missing compiler")?);
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let file = root.join("main.typ");
        fs::write(&file, "unchanged")?;
        fs::write(root.join("part.typ"), "#rect(width:40pt,height:24pt)")?;
        let token = "abc123";
        let marked = r##"#link("https://vez.invalid/abc123/0")[#include "part.typ"]
#link("https://vez.invalid/abc123/1")[a] #pagebreak() #link("https://vez.invalid/abc123/1")[b]"##;
        let source = root.join(".vez-layout-abc123.typ");
        if let Some(helper) = std::env::var_os("VEZ_TEST_PDF_WORKER") {
            let options = serde_json::json!({"file":file,"root":root});
            let data = smol::block_on(figure_frames(
                &exe,
                &PathBuf::from(helper),
                &options,
                marked.to_owned(),
                token,
            ))?;
            assert_eq!(data.len(), 1);
            let [i, page, x, y, r, b, _, _] = data[0];
            assert_eq!((i, page), (0., 0.));
            assert!((r - x - 40.).abs() < 0.01 && (b - y - 24.).abs() < 0.01);
        } else {
            let _guard = super::super::preview_platform::query_file(&source, marked)?;
            let result = smol::block_on(pdf(&exe, root, &source, &Value::Null))?;
            assert!(result.path.is_file());
        }
        assert!(!source.exists());
        assert_eq!(fs::read_to_string(file)?, "unchanged");
        Ok(())
    }

    #[test]
    #[ignore = "runs with the bundled Tinymist"]
    fn saved_paper_and_low_ram() -> Result<()> {
        let exe = PathBuf::from(std::env::var_os("VEZ_TEST_TINYMIST").context("Missing compiler")?);
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let main = root.join("資料 A.typ");
        let chapter = root.join("章.typ");
        fs::write(&main, "= One\n#pagebreak()\n#include \"章.typ\"")?;
        fs::write(&chapter, "Two")?;
        let original = main.with_extension("pdf");
        fs::write(&original, b"untouched")?;
        let mut cache = PageCache::default();
        let opts = Value::Null;
        let render = |i, cache: &mut PageCache| {
            smol::block_on(cache.page(&exe, root, &main, &opts, i, false))
        };
        let first = render(2, &mut cache)?;
        assert_eq!(first.page, Some((2, 2)));
        assert!(Arc::ptr_eq(&first, &render(2, &mut cache)?));
        assert_ne!(first.path, render(1, &mut cache)?.path);
        fs::write(&chapter, "Six")?;
        assert!(!Arc::ptr_eq(&first, &render(2, &mut cache)?));
        let png = fs::read(&first.path)?;
        assert!(
            u32::from_be_bytes(png[20..24].try_into()?)
                > u32::from_be_bytes(png[16..20].try_into()?)
        );
        assert_eq!(render(9, &mut cache)?.page, Some((1, 2)));
        let path = first.path.clone();
        drop(first);
        drop(cache);
        assert!(!path.exists());
        fs::write(&chapter, "#sys.inputs.title")?;
        let options = serde_json::json!({"inputs":{"title":"Two words"},"fonts":["$root"]});
        let file = smol::block_on(pdf(&exe, root, &main, &options))?;
        let path = file.path.clone();
        assert!(path.is_file());
        let exported = root.join("export.pdf");
        for _ in 0..2 {
            preview_root::write_pdf(&exported, fs::File::open(&path)?)?;
            assert_eq!(fs::read(&exported)?, fs::read(&path)?);
        }
        assert!(preview_root::write_pdf(&main, fs::File::open(&path)?).is_err());
        fs::write(&main, "#unknown_variable")?;
        assert!(smol::block_on(pdf(&exe, root, &main, &options)).is_err());
        assert!(path.is_file());
        drop(file);
        assert!(!path.exists());
        assert_eq!(fs::read(original)?, b"untouched");
        Ok(())
    }
}
