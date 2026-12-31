// SPDX-License-Identifier: GPL-3.0-or-later
//! The CLI and editor use the same isolated PDFium worker and limits.
use super::compiler;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use smol::{future, io::AsyncWriteExt as _, process::Command};
use std::{path::Path, time::Duration};

pub(super) fn run(cmd: &mut Command, input: Option<&[u8]>, timeout: Duration) -> Result<Vec<u8>> {
    if input.is_some() {
        cmd.stdin(std::process::Stdio::piped());
    }
    let mut child = cmd.spawn().context("Cannot start the bundled tool")?;
    let stdout = child.stdout.take().context("Missing output")?;
    let stderr = child.stderr.take().context("Missing error stream")?;
    smol::block_on(future::or(
        async {
            let send = async {
                if let Some(bytes) = input {
                    let mut stream = child.stdin.take().context("Missing worker input")?;
                    stream.write_all(bytes).await?;
                    // Windows pipes use an asynchronous buffered writer. Drain it
                    // before closing stdin or the child can observe an empty request.
                    stream.flush().await?;
                }
                anyhow::Ok(())
            };
            let receive = future::try_zip(
                compiler::read_limited(stdout, 16 << 20),
                compiler::read_limited(stderr, 1 << 20),
            );
            let (_, (data, errors)) = future::try_zip(send, receive).await?;
            ensure!(
                child.status().await?.success(),
                "The bundled tool failed: {}",
                String::from_utf8_lossy(&errors).trim()
            );
            Ok(data)
        },
        async {
            smol::Timer::after(timeout).await;
            bail!("The bundled tool timed out");
        },
    ))
}

pub fn available() -> bool {
    super::preview_platform::helper("vez-pdf").is_ok_and(|worker| {
        worker.is_file()
            && worker
                .with_file_name(format!(
                    "{}pdfium{}",
                    std::env::consts::DLL_PREFIX,
                    std::env::consts::DLL_SUFFIX
                ))
                .is_file()
    })
}

pub fn quotes(path: &Path, request: &Value, timeout: Duration) -> Result<Value> {
    let worker = super::preview_platform::helper("vez-pdf")?;
    let bytes = serde_json::to_vec(request)?;
    ensure!(
        path.is_absolute() && path.is_file() && bytes.len() <= 1 << 20,
        "Invalid PDF request."
    );
    let result = run(
        compiler::command(&worker).arg("pdf-quotes").arg(path),
        Some(&bytes),
        timeout,
    )?;
    let data: Value = serde_json::from_slice(&result)?;
    ensure!(
        data["pages"].as_u64().is_some_and(|n| n > 0),
        "Invalid PDF result"
    );
    Ok(data)
}

pub fn report(path: &Path, mode: &str) -> Result<Value> {
    ensure!(
        path.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf")),
        "Expected a PDF file"
    );
    ensure!(
        matches!(
            mode,
            "layout" | "stats" | "inspect" | "manuscript" | "sizes"
        ),
        "Unknown PDF operation"
    );
    let worker = super::preview_platform::helper("vez-pdf")?;
    ensure!(
        worker.is_file(),
        "This command requires the desktop package with vez-pdf and PDFium"
    );
    let data = run(
        compiler::command(&worker)
            .arg("pdf-report")
            .arg(path)
            .arg(mode),
        None,
        Duration::from_secs(60),
    )?;
    let result: Value = serde_json::from_slice(&data)?;
    ensure!(
        result["pages"].as_u64().is_some_and(|pages| pages > 0),
        "Missing page count"
    );
    Ok(result)
}

pub fn check_images(data: &Value, threshold: u64, diagnostics: &mut Vec<Value>) -> Result<()> {
    let mut seen = std::collections::BTreeSet::new();
    let pages = data["pages"].as_u64().context("Missing PDF pages")?;
    for image in data["images"]
        .as_array()
        .context("Missing PDF image measurements")?
    {
        let page = image["page"]
            .as_u64()
            .filter(|p| (1..=pages).contains(p))
            .context("Invalid image page")?;
        let dpi = image["dpi"]
            .as_f64()
            .filter(|d| *d > 0.)
            .context("Invalid image resolution")?;
        let bounds: [f64; 4] = serde_json::from_value(image["bounds"].clone())?;
        // A single repeated background or tiled graphic should not flood
        // the diagnostics. Allow for PDF floating-point rounding at the limit.
        if dpi + 0.01 < threshold as f64 && seen.insert(page) {
            diagnostics.push(json!({"severity":"warning","origin":"vez-pdf","page":page,
                "code":"VEZ_LOW_DPI_IMAGE","bounds":bounds,"dpi":dpi,"minImageDpi":threshold,
                "message":format!("Image resolution {dpi:.1} dpi is below {threshold} dpi.")}));
        }
    }
    Ok(())
}

pub fn layout(pdf: &Path, diagnostics: &mut Vec<Value>) -> Result<Value> {
    let data = report(pdf, "manuscript")?;
    let pages = data["pages"].as_u64().context("Invalid page count")?;
    for issue in data["issues"].as_array().context("Missing layout checks")? {
        let page = issue["page"]
            .as_u64()
            .filter(|n| (1..=pages).contains(n))
            .context("Invalid layout page")?;
        let bounds = issue["bounds"]
            .as_array()
            .context("Invalid layout rectangle")?;
        ensure!(
            bounds.len() == 4
                && bounds.iter().all(Value::is_number)
                && issue["code"].is_string()
                && issue["message"].is_string(),
            "Invalid layout finding"
        );
        diagnostics.push(json!({"severity":"warning","origin":"vez-pdf","page":page,
            "code":issue["code"],"message":issue["message"],"bounds":bounds}));
    }
    Ok(data)
}

/// PNG bytes never cross the control pipe. Keep staging on the destination
/// volume, preflight the whole request and publish each page atomically.
pub fn render(
    pdf: &Path,
    mut request: Value,
    output: &Path,
    file_output: bool,
    replace: bool,
    validate: impl Fn(&Path) -> Result<()>,
) -> Result<Value> {
    use std::{fs, io::Read};
    ensure!(available(), "Rendering requires vez-pdf and PDFium");
    ensure!(
        pdf.is_file()
            && pdf
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("pdf")),
        "Expected a PDF file"
    );
    let output = std::path::absolute(output)?;
    let dir = if file_output {
        ensure!(
            output
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("png"))
                && output
                    .file_name()
                    .is_some_and(|n| !n.to_string_lossy().contains(':')),
            "Expected a PNG destination"
        );
        output.parent().context("Missing PNG directory")?
    } else {
        &output
    };
    let pages = request["pages"]
        .as_array()
        .context("Missing page numbers")?;
    ensure!(
        (1..=32).contains(&pages.len()) && (!file_output || pages.len() == 1),
        "Choose one page for a single PNG"
    );
    fs::create_dir_all(dir)?;
    let stage = tempfile::tempdir_in(dir)?;
    let mut targets = Vec::new();
    for page in pages {
        let n = page
            .as_u64()
            .filter(|n| *n > 0)
            .context("Invalid page number")?;
        let name = format!("page-{n:04}.png");
        let target = if file_output {
            output.clone()
        } else {
            dir.join(&name)
        };
        ensure!(!target.is_symlink(), "Cannot replace a link");
        validate(&target)?;
        let existing = target.try_exists()?;
        if existing {
            ensure!(replace && target.is_file(), "Choose a new PNG destination");
            let mut signature = [0u8; 8];
            fs::File::open(&target)?.read_exact(&mut signature)?;
            ensure!(
                &signature == b"\x89PNG\r\n\x1a\n",
                "Cannot replace a non-PNG file"
            );
        }
        targets.push((n, stage.path().join(name), target, existing));
    }
    request["stage"] = json!(stage.path());
    let input = serde_json::to_vec(&request)?;
    ensure!(input.len() <= 1 << 20, "Render request too large");
    let worker = super::preview_platform::helper("vez-pdf")?;
    let bytes = run(
        compiler::command(&worker).arg("pdf-render").arg(pdf),
        Some(&input),
        Duration::from_secs(90),
    )?;
    let mut result: Value = serde_json::from_slice(&bytes)?;
    let images = result["images"]
        .as_array_mut()
        .context("Missing rendered pages")?;
    ensure!(images.len() == targets.len(), "Unexpected page count");
    for (image, (n, path, target, _)) in images.iter_mut().zip(&targets) {
        ensure!(
            image["page"] == *n && path.is_file() && !path.is_symlink(),
            "Invalid rendered page"
        );
        image["path"] = json!(target);
    }
    for (_, file, target, existing) in targets {
        let staged = tempfile::TempPath::try_from_path(file)?;
        if existing {
            staged.persist(target)?;
        } else {
            staged.persist_noclobber(target)?;
        }
    }
    Ok(result)
}

pub fn render_issues(
    pdf: &Path,
    diagnostics: &Value,
    dir: &Path,
    validate: impl Fn(&Path) -> Result<()>,
) -> Result<Value> {
    let mut guides = std::collections::BTreeMap::<u64, Vec<&Value>>::new();
    for issue in diagnostics.as_array().context("Missing diagnostics")? {
        if issue["origin"] == "vez-pdf"
            && let Some(page) = issue["page"].as_u64()
        {
            if guides.len() == 16 && !guides.contains_key(&page) {
                continue;
            }
            let boxes = guides.entry(page).or_default();
            if issue["bounds"].is_array() && boxes.len() < 128 {
                boxes.push(&issue["bounds"]);
            }
        }
    }
    if guides.is_empty() {
        return Ok(json!([]));
    }
    let request = json!({"pages":guides.keys().collect::<Vec<_>>(),"guides":guides,"dpi":144});
    Ok(render(pdf, request, dir, false, true, validate)?["images"].take())
}
