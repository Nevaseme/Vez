// SPDX-License-Identifier: GPL-3.0-or-later
//! Check one saved or staged project. The caller supplies its snapshot and
//! compiler settings. Tinymist never receives a user's PDF as a destination.
use super::compiler;
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use smol::future;
use std::{
    fs::File,
    io::Read,
    path::{Component, Path, PathBuf},
    process::ExitStatus,
    time::Duration,
};

const MAX_DIAGNOSTICS: usize = 4096;
const MAX_PDF: u64 = 512 << 20;

async fn run(
    cmd: &mut smol::process::Command,
    dir: &Path,
    timeout: Duration,
) -> Result<(ExitStatus, Vec<u8>, Vec<u8>)> {
    let mut child = cmd
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .spawn()
        .context("Could not start Tinymist")?;
    let out = child.stdout.take().context("Missing Tinymist output")?;
    let err = child
        .stderr
        .take()
        .context("Missing Tinymist diagnostics")?;
    // Drain both pipes concurrently. compiler::command kills the process
    // when dropped on timeout or after an output limit is exceeded.
    future::or(
        async {
            let (stdout, stderr) = future::try_zip(
                compiler::read_limited(out, 1 << 20),
                compiler::read_limited(err, 8 << 20),
            )
            .await?;
            Ok((child.status().await?, stdout, stderr))
        },
        async {
            smol::Timer::after(timeout).await;
            anyhow::bail!("Tinymist timed out")
        },
    )
    .await
}

/// The banner's first line identifies the installed engine without host,
/// build-time or installation-specific details.
async fn version(exe: &Path, dir: &Path) -> Result<String> {
    let (status, out, _) = run(
        compiler::command(exe).arg("--version"),
        dir,
        Duration::from_secs(5),
    )
    .await?;
    ensure!(status.success(), "Tinymist version query failed");
    let banner = std::str::from_utf8(&out)?
        .lines()
        .next()
        .unwrap_or("")
        .trim();
    ensure!(banner.starts_with("tinymist "), "Invalid Tinymist version");
    Ok(banner.to_owned())
}

fn location(line: &str) -> Option<(String, u32, u32)> {
    // Split from the end so colons in filenames do not shift the fields.
    // Tinymist 0.15.14 prints 1-based lines and 0-based Unicode scalar columns.
    let value = line.trim().strip_prefix("┌─ ")?;
    let (value, column) = value.rsplit_once(':')?;
    let (name, row) = value.rsplit_once(':')?;
    let row = row.parse::<u32>().ok()?;
    let column = column.parse::<u32>().ok()?.checked_add(1)?;
    if row == 0
        || name.is_empty()
        || !Path::new(name)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    Some((name.replace(std::path::MAIN_SEPARATOR, "/"), row, column))
}

// Keep the same allowlist for CLI flags, profiles and saved report replay.
// Tinymist validates compatibility between individual standards.
pub fn pdf_standard(value: &str) -> Result<&str> {
    let mut seen = std::collections::BTreeSet::new();
    ensure!(
        value.len() <= 64
            && value.split(',').all(|name| matches!(
                name,
                "1.4"
                    | "1.5"
                    | "1.6"
                    | "1.7"
                    | "2.0"
                    | "a-1b"
                    | "a-1a"
                    | "a-2b"
                    | "a-2u"
                    | "a-2a"
                    | "a-3b"
                    | "a-3u"
                    | "a-3a"
                    | "a-4"
                    | "a-4f"
                    | "a-4e"
                    | "ua-1"
            ) && seen.insert(name)),
        "Unsupported or repeated PDF standard"
    );
    Ok(value)
}

fn diagnostics(log: &str, root: &Path) -> Result<Vec<Value>> {
    let mut log = log.replace("\r\n", "\n");
    // Keep the excerpt, inclusion trace and any help or hints together.
    // Remove the staging directory from source locations and messages.
    if root.parent().is_some() {
        let prefix = root.join("");
        let prefix = prefix.to_str().context("Invalid project path")?;
        log = log.replace(prefix, "");
    }
    let mut blocks: Vec<(&str, &str, String)> = Vec::new();
    for line in log.lines() {
        if let Some((severity @ ("error" | "warning"), message)) = line.split_once(": ")
            && blocks.last().is_none_or(|(_, _, b)| b.ends_with("\n\n"))
        {
            ensure!(
                blocks.len() < MAX_DIAGNOSTICS,
                "Too many Tinymist diagnostics"
            );
            blocks.push((severity, message, String::new()));
        }
        if let Some((_, _, block)) = blocks.last_mut() {
            block.push_str(line);
            block.push('\n');
        }
    }
    Ok(blocks
        .into_iter()
        .map(|(severity, message, block)| {
            let raw = block.trim_end();
            // The inclusion site in a help message is not the error location.
            let pos = block
                .lines()
                .take_while(|line| !line.starts_with("help: ") && !line.starts_with("hint: "))
                .find_map(location);
            let mut item = json!({
                "origin": "tinymist",
                "severity": severity,
                "message": message,
                "path": pos.as_ref().map(|p| &p.0),
                "line": pos.as_ref().map(|p| p.1),
                "column": pos.as_ref().map(|p| p.2),
                "raw": raw,
            });
            if severity == "warning"
                && let Some(font) = message.strip_prefix("unknown font family: ")
            {
                item["code"] = json!("VEZ_FONT_FALLBACK");
                item["font"] = json!(font);
            }
            item
        })
        .collect())
}

// macOS temp roots may use /var, while diagnostics use /private/var.
// On Windows avoid exposing verbatim disk prefixes in the command line.
fn real_path(path: &Path) -> Result<PathBuf> {
    let path = path.canonicalize()?;
    #[cfg(windows)]
    if let Some(Component::Prefix(prefix)) = path.components().next()
        && matches!(prefix.kind(), std::path::Prefix::VerbatimDisk(_))
        && let Some(plain) = path.to_str().and_then(|s| s.strip_prefix(r"\\?\"))
    {
        return Ok(PathBuf::from(plain));
    }
    Ok(path)
}

/// A verified temporary PDF is published by the caller only after checking
/// the dependency hashes one last time. A failed or abandoned check cleans up.
pub struct Run {
    pub diagnostics: Vec<Value>,
    pub version: String,
    pub pdf: Option<tempfile::TempPath>,
    // A check without an export still needs this directory during PDF inspection.
    _scratch: tempfile::TempDir,
}

pub fn compile(
    exe: &Path,
    root: &Path,
    main: &Path,
    options: &Value,
    output: Option<&Path>,
    packages: Option<&Path>,
) -> Result<Run> {
    ensure!(
        root.is_absolute() && main.is_absolute(),
        "Use absolute paths for the project and main file"
    );
    let root = real_path(root)?;
    let main = real_path(main)?;
    ensure!(
        root.is_dir() && main.is_file() && main.starts_with(&root),
        "Select a file inside the project"
    );
    if let Some(dest) = output {
        ensure!(
            dest.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
                && (!dest.exists() || real_path(dest)? != main),
            "Choose a PDF output distinct from the source"
        );
    }
    let dir = tempfile::tempdir()?;
    let staging = output.and_then(Path::parent).unwrap_or_else(|| dir.path());
    // Tinymist replaces the file when exporting. Close the initial handle
    // before starting it, then open the actual output for validation.
    let pdf = tempfile::Builder::new()
        .prefix(".vez-")
        .suffix(".pdf")
        .tempfile_in(staging)?
        .into_temp_path();
    let mut cmd = compiler::command(exe);
    // The pinned registry otherwise falls back to the user's package store
    // and may fetch a missing @preview package. Only snapshot paths are valid.
    let cache = dir.path().join("cache");
    std::fs::create_dir(&cache)?;
    cmd.arg("compile")
        .env_remove("TYPST_FONT_PATHS")
        .arg("--package-path")
        .arg(packages.unwrap_or(&cache))
        .arg("--package-cache-path")
        .arg(&cache);
    // No external proxy or registry request on an unexpected dynamic import.
    for key in ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"] {
        cmd.env(key, "http://127.0.0.1:0");
    }
    cmd.env_remove("NO_PROXY").env_remove("no_proxy");
    compiler::options(&mut cmd, &root, options)?;
    if let Some(standard) = options["pdfStandard"].as_str() {
        cmd.arg("--pdf-standard").arg(pdf_standard(standard)?);
    }
    cmd.arg("--root").arg(&root).arg(&main).arg(&*pdf);
    // The version probe and the actual compile are independent child processes.
    // Poll both on this worker without another runtime or two sequential waits.
    let (version, (status, _, err)) = smol::block_on(future::try_zip(
        version(exe, dir.path()),
        run(&mut cmd, dir.path(), Duration::from_secs(120)),
    ))?;
    let diagnostics = diagnostics(&String::from_utf8_lossy(&err), &root)?;
    let pdf = if status.success() {
        let mut file = File::options()
            .read(true)
            .write(output.is_some())
            .open(&pdf)
            .context("Tinymist produced no PDF")?;
        ensure!(
            file.metadata()?.len() <= MAX_PDF,
            "Tinymist PDF is too large"
        );
        let mut magic = [0; 5];
        file.read_exact(&mut magic)?;
        ensure!(&magic == b"%PDF-", "Invalid Tinymist PDF");
        if output.is_some() {
            file.sync_all()?;
        }
        Some(pdf)
    } else {
        ensure!(
            status.code() == Some(1) && diagnostics.iter().any(|d| d["severity"] == "error"),
            "Tinymist did not complete the check ({status})"
        );
        None
    };
    Ok(Run {
        _scratch: dir,
        version,
        diagnostics,
        pdf,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn keep_notes_with_the_primary_diagnostic() -> Result<()> {
        let root = tempfile::tempdir()?;
        let file = root.path().join("章").join("a.typ");
        let log = format!(
            "error: bad value\r\n  ┌─ {}:3:0\r\n  │\r\n\r\nhelp: while calling f\r\n  ┌─ main.typ:2:1\r\n\r\nwarning: missing font\n\nhelp: while including\n  ┌─ main.typ:4:2\n",
            file.display()
        );
        let d = diagnostics(&log, root.path())?;
        assert_eq!(d.len(), 2);
        assert_eq!(d[0]["message"], "bad value");
        assert_eq!(d[0]["path"], "章/a.typ");
        assert_eq!(d[0]["line"], 3);
        assert_eq!(d[0]["column"], 1);
        assert!(d[0]["raw"].as_str().unwrap().contains("while calling f"));
        assert!(
            !d[0]["raw"]
                .as_str()
                .unwrap()
                .contains(&*root.path().to_string_lossy())
        );
        assert_eq!(d[1]["severity"], "warning");
        assert!(d[1]["path"].is_null() && d[1]["line"].is_null() && d[1]["column"].is_null());
        assert!(location("┌─ ../outside.typ:1:1").is_none());
        assert!(location("┌─ main.typ:0:1").is_none());
        assert!(location("┌─ main.typ:3:4294967295").is_none());
        assert!(diagnostics(&"warning: x\n\n".repeat(MAX_DIAGNOSTICS + 1), root.path()).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "requires VEZ_TEST_TINYMIST"]
    fn bundled_check_preserves_files_and_counts_unicode_scalars() -> Result<()> {
        let exe = PathBuf::from(std::env::var_os("VEZ_TEST_TINYMIST").context("Missing compiler")?);
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let main = root.join("main.typ");
        let chapter = root.join("章 1.typ");
        let published = root.join("main.pdf");
        fs::write(&published, b"preserve this PDF")?;
        fs::write(&main, "#include \"章 1.typ\"")?;
        fs::write(&chapter, "First\n日本語🧪 #bad")?;
        let options = json!({"system":false,"inputs":{"sample":"a b=c"}});
        let result = compile(&exe, root, &main, &options, Some(&published), None)?;
        assert!(result.pdf.is_none());
        assert!(result.version.starts_with("tinymist "));
        assert_eq!(fs::read(&published)?, b"preserve this PDF");
        let d = &result.diagnostics[0];
        assert_eq!(d["origin"], "tinymist");
        assert_eq!(d["severity"], "error");
        assert_eq!(d["path"], "章 1.typ");
        assert_eq!(d["line"], 2);
        assert_eq!(d["column"], 7);
        assert!(d["raw"].as_str().unwrap().contains("main.typ"));
        fs::write(
            &chapter,
            "#set text(font: \"Missing-Font-Vez\")\n#assert(sys.inputs.sample == \"a b=c\")\nText",
        )?;
        let result = compile(&exe, root, &main, &options, None, None)?;
        assert!(result.pdf.is_some());
        assert_eq!(result.diagnostics[0]["severity"], "warning");
        assert_eq!(result.diagnostics[0]["code"], "VEZ_FONT_FALLBACK");
        assert_eq!(fs::read(&published)?, b"preserve this PDF");
        let result = compile(&exe, root, &main, &options, Some(&published), None)?;
        assert!(result.pdf.is_some());
        result.pdf.unwrap().persist(&published)?;
        assert!(fs::read(&published)?.starts_with(b"%PDF-"));
        assert_eq!(fs::read_dir(root)?.count(), 3);
        Ok(())
    }
}
