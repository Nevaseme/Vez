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

pub use super::paper_pdf::{render, report as pdf};

pub(crate) fn helper(name: &str) -> std::io::Result<PathBuf> {
    Ok(env::current_exe()?.with_file_name(format!("{name}{}", env::consts::EXE_SUFFIX)))
}

/// Managed Windows uses a stable bootstrap to select the active slot and
/// separate profile (including official-editor replacement and rollback).
/// Never take the native client from the environment or working directory.
fn desktop(app: &Path, _launch: bool) -> Result<(PathBuf, PathBuf, PathBuf)> {
    #[cfg(unix)]
    if let Some(bundle) = crate::desktop_bundle::Bundle::discover(app)? {
        if _launch {
            bundle.prepare()?;
        }
        return Ok((bundle.editor, app.join("cli"), bundle.profile));
    }
    ensure!(
        app.file_name().is_some_and(|part| part == "app"),
        "Use the CLI in a desktop package"
    );
    #[cfg(windows)]
    if env::var_os("VEZ_MANAGED_VERSION").is_some() {
        let editor = PathBuf::from(
            env::var_os("VEZ_MANAGED_EDITOR")
                .context("Vez is disabled. Enable it to open files.")?,
        );
        let profile =
            PathBuf::from(env::var_os("VEZ_MANAGED_PROFILE").context("Missing Vez profile")?);
        let client = binary(&app.join("bin"), "zed");
        ensure!(
            client.is_file()
                && !client.is_symlink()
                && editor.is_absolute()
                && editor.is_file()
                && profile.is_absolute(),
            "Invalid managed desktop installation"
        );
        return Ok((editor, client, profile));
    }
    let root = app.parent().context("Missing desktop directory")?;
    let profile = root.join("profile");
    let editor = binary(app, "zed");
    let client = binary(app, "cli");
    ensure!(
        editor.is_file()
            && client.is_file()
            && profile.is_dir()
            && !profile.is_symlink()
            && profile.join("config").is_dir()
            && !profile.join("config").is_symlink(),
        "Use the CLI included in a Vez desktop trial to open the editor"
    );
    Ok((editor, client, profile))
}

pub fn can_open() -> bool {
    env::current_exe()
        .ok()
        .is_some_and(|exe| exe.parent().is_some_and(|app| desktop(app, false).is_ok()))
}

pub use super::paper_pdf::available as has_pdf;

fn request(app: &Path, path: &Path, preview: bool) -> Result<Command> {
    let (editor, client, profile) = desktop(app, true)?;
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
        "VEZ_MANAGED_VERSION",
        "VEZ_MANAGED_EDITOR",
        "VEZ_MANAGED_PROFILE",
    ] {
        cmd.env_remove(key);
    }
    #[cfg(unix)]
    if app.ends_with("app") {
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
