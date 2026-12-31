// SPDX-License-Identifier: GPL-3.0-or-later
//! Resolve only companions of the installed executable, never a manuscript or PATH.
use super::compiler;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use smol::{future, process::Command};
use std::{
    env,
    path::{Path, PathBuf},
    time::Duration,
};

fn binary(dir: &Path, name: &str) -> PathBuf {
    dir.join(name).with_extension(env::consts::EXE_EXTENSION)
}

pub fn compiler_path() -> Result<PathBuf> {
    let exe = env::current_exe()?;
    let dir = exe.parent().context("Missing CLI directory")?;
    let engine = binary(dir, "tinymist");
    if engine.is_file() || dir.file_name().is_none_or(|name| name != "app") {
        return Ok(engine);
    }
    Ok(binary(
        &dir.parent()
            .context("Missing installation")?
            .join("runtime"),
        "tinymist",
    ))
}

fn run(cmd: &mut Command) -> Result<Vec<u8>> {
    let mut child = cmd.spawn().context("Cannot start the bundled tool")?;
    let stdout = child.stdout.take().context("Missing output")?;
    let stderr = child.stderr.take().context("Missing error stream")?;
    smol::block_on(future::or(
        async {
            let (data, errors) = future::try_zip(
                compiler::read_limited(stdout, 16 << 20),
                compiler::read_limited(stderr, 1 << 20),
            )
            .await?;
            ensure!(
                child.status().await?.success(),
                "The bundled tool failed: {}",
                String::from_utf8_lossy(&errors).trim()
            );
            Ok(data)
        },
        async {
            smol::Timer::after(Duration::from_secs(60)).await;
            bail!("The bundled tool timed out");
        },
    ))
}

pub fn pdf(path: &Path, mode: &str) -> Result<Value> {
    ensure!(
        path.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf")),
        "Expected a PDF file"
    );
    ensure!(
        matches!(mode, "layout" | "stats" | "inspect"),
        "Unknown PDF operation"
    );
    let worker = env::current_exe()?.with_file_name(format!("vez-pdf{}", env::consts::EXE_SUFFIX));
    ensure!(
        worker.is_file(),
        "This command requires the desktop package with vez-pdf and PDFium"
    );
    let data = run(compiler::command(&worker)
        .arg("pdf-report")
        .arg(path)
        .arg(mode))?;
    let result: Value = serde_json::from_slice(&data)?;
    ensure!(
        result["pages"].as_u64().is_some_and(|pages| pages > 0),
        "Missing page count"
    );
    Ok(result)
}

fn request(app: &Path, path: &Path, preview: bool) -> Result<Command> {
    let root = app.parent().context("Missing desktop directory")?;
    let profile = root.join("profile");
    let editor = binary(app, "zed");
    let client = binary(app, "cli");
    ensure!(
        app.file_name().is_some_and(|part| part == "app")
            && editor.is_file()
            && client.is_file()
            && profile.is_dir()
            && !profile.is_symlink()
            && profile.join("config").is_dir()
            && !profile.join("config").is_symlink(),
        "Use the CLI included in a Vez desktop trial to open the editor"
    );
    let mut cmd = compiler::command(&client);
    cmd.args(["--classic", "--zed"])
        .arg(editor)
        .arg("--user-data-dir")
        .arg(&profile);
    for key in [
        "ZED_FORCE_CLI_MODE",
        "ZED_SERVER_URL",
        "ZED_ASKPASS_SOCKET",
        "VEZ_OPEN_PREVIEW",
    ] {
        cmd.env_remove(key);
    }
    #[cfg(unix)]
    {
        let home = profile.join("home");
        ensure!(!home.is_symlink(), "Invalid trial profile");
        std::fs::create_dir_all(&home)?;
        cmd.env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .env("XDG_STATE_HOME", home.join(".local/state"));
        for key in [
            "FLATPAK_XDG_CONFIG_HOME",
            "FLATPAK_XDG_DATA_HOME",
            "FLATPAK_XDG_CACHE_HOME",
            "FLATPAK_XDG_STATE_HOME",
        ] {
            cmd.env_remove(key);
        }
    }
    if preview {
        ensure!(
            path.is_file()
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("typ")),
            "Preview requires a .typ file"
        );
        cmd.arg("--vez-preview");
    }
    cmd.arg("--").arg(path);
    Ok(cmd)
}

pub fn open(path: &Path, preview: bool) -> Result<Value> {
    let exe = env::current_exe()?;
    let app = exe.parent().context("Missing application directory")?;
    // Zed can inherit pipe handles from its launcher. An EOF on those
    // pipes would then arrive only when the user exits the editor. The
    // native client already exits with the acknowledgement from Zed.
    let mut cmd = request(app, path, preview)?;
    cmd.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    smol::block_on(future::or(
        async {
            ensure!(
                cmd.status().await?.success(),
                "Zed did not accept the request"
            );
            Ok(())
        },
        async {
            smol::Timer::after(Duration::from_secs(60)).await;
            bail!("Zed did not respond within 60 seconds")
        },
    ))?;
    Ok(json!({"requested": if preview {"preview"} else {"open"}}))
}
