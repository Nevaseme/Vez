// SPDX-License-Identifier: GPL-3.0-or-later
//! Explicit Windows-only tools. Core writing and preview commands never spawn this process.
use super::*;

pub(super) fn available() -> bool {
    static INSTALLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *INSTALLED.get_or_init(|| preview_platform::helper("TypstTools").is_ok_and(|p| p.is_file()))
}

fn writing_helper() -> Result<util::command::Command> {
    use util::command::Stdio;
    let exe = preview_platform::helper("TypstTools")?;
    ensure!(
        exe.is_file(),
        "Writing tools are unavailable in this installation."
    );
    let mut child = util::command::new_command(&exe);
    child
        .current_dir(exe.parent().context("Missing app directory")?)
        .kill_on_drop(true)
        .stdout(Stdio::piped());
    Ok(child)
}

pub(super) async fn insert_dialog(
    kind: &str,
    file: &std::path::Path,
    root: &std::path::Path,
) -> Result<String> {
    use util::command::Stdio;
    let mut child = writing_helper()?
        .arg(kind)
        .arg(file)
        .arg(root)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let out = child.stdout.take().context("Missing output pipe")?;
    let err = child.stderr.take().context("Missing error pipe")?;
    let (data, log) = smol::future::try_zip(
        compiler::read_limited(out, 64 << 20),
        compiler::read_limited(err, 8 << 20),
    )
    .await?;
    ensure!(
        child.status().await?.success(),
        "{}",
        String::from_utf8_lossy(&log).trim()
    );
    let mut text = String::from_utf8(data)?;
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    Ok(text)
}

// Snapshot only on explicit requests. Helpers receive text through a pipe,
// never on the command line. Accept a single bounded edit against its version.
pub(super) async fn request(mode: &str, payload: Value) -> Result<Value> {
    use smol::io::AsyncWriteExt;
    use util::command::Stdio;
    let mut child = writing_helper()?
        .arg("writing")
        .arg(mode)
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().context("Missing input pipe")?;
    // The helper may keep a dialog open. Release both the document and
    // the wire buffer before waiting for it, especially for large PDFs.
    {
        let encoded = serde_json::to_vec(&payload)?;
        drop(payload);
        input.write_all(&encoded).await?;
        // On Windows the async pipe buffers writes on a worker thread.
        // Drain it before closing stdin or the helper can see a truncated request.
        input.flush().await?;
    }
    drop(input);
    let out = child.stdout.take().context("Missing output pipe")?;
    let bytes = compiler::read_limited(out, (64 << 20) - 1).await?;
    ensure!(child.status().await?.success(), "Writing tool failed");
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    let reply: Value = serde_json::from_slice(&bytes)?;
    if let Some(msg) = reply["error"].as_str() {
        anyhow::bail!("{msg}")
    }
    Ok(reply)
}
