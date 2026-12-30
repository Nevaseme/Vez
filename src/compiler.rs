// SPDX-License-Identifier: GPL-3.0-or-later
//! The saved preview and profiler must agree on fonts, inputs and process
//! lifetime. No shell interpolation or lookup through the project's PATH.
use anyhow::{Context as _, Result, ensure};
use serde_json::Value;
use smol::{io::AsyncReadExt, process::Command};
use std::{path::Path, process::Stdio};

pub(super) fn command(binary: &Path) -> Command {
    let mut cmd = smol::process::Command::new(binary);
    #[cfg(windows)]
    {
        use smol::process::windows::CommandExt as _;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    cmd
}

pub(super) fn options(cmd: &mut Command, root: &Path, options: &Value) -> Result<()> {
    if options["system"] == false {
        cmd.arg("--ignore-system-fonts");
    }
    if let Some(fonts) = options["fonts"].as_array() {
        for path in fonts
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            let path =
                root.join(path.replace("$root", root.to_str().context("Invalid project path")?));
            #[cfg(windows)]
            {
                use std::path::{Component, Prefix};
                ensure!(
                    matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)|Prefix::VerbatimDisk(_))),
                    "Select a local font directory"
                );
            }
            cmd.arg("--font-path").arg(path);
        }
    }
    if let Some(inputs) = options["inputs"].as_object() {
        for (key, value) in inputs {
            ensure!(!key.contains('='), "Invalid input name");
            let value = value.as_str().context("Tinymist inputs must be strings")?;
            cmd.arg("--input").arg(format!("{key}={value}"));
        }
    }
    Ok(())
}

pub(super) async fn read_limited(
    pipe: impl smol::io::AsyncRead + Unpin,
    limit: u64,
) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    pipe.take(limit + 1).read_to_end(&mut data).await?;
    ensure!(data.len() as u64 <= limit, "Tool output is too large");
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_limit_accepts_exact_size_and_rejects_extra_bytes() {
        let input = b"1234";
        assert_eq!(smol::block_on(read_limited(&input[..], 4)).unwrap(), input);
        assert!(smol::block_on(read_limited(&input[..], 3)).is_err());
    }
}
