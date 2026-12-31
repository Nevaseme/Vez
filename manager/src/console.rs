// SPDX-License-Identifier: GPL-3.0-or-later
//! Stable bin/vez.exe. Resolve the selected slot on every invocation.
mod installation;

use serde_json::json;
use std::{
    env,
    ffi::OsString,
    io,
    path::PathBuf,
    process::{self, Command},
};

fn root() -> io::Result<PathBuf> {
    #[cfg(feature = "fixture")]
    let base = env::var_os("ZTM_TEST_ROOT").map(PathBuf::from);
    #[cfg(not(feature = "fixture"))]
    let base = dirs::data_local_dir().map(|path| path.join("ZedTypst"));
    base.ok_or_else(|| io::Error::other("Vez profile not found."))
}

fn run(args: &[OsString]) -> io::Result<i32> {
    let desktop = matches!(
        args.first().and_then(|s| s.to_str()),
        Some("open" | "preview" | "capabilities")
    );
    let target = installation::resolve(&root()?, &env::current_exe()?, desktop)?;
    let mut command = Command::new(target.executable);
    for key in [
        "VEZ_MANAGED_VERSION",
        "VEZ_MANAGED_EDITOR",
        "VEZ_MANAGED_PROFILE",
    ] {
        command.env_remove(key);
    }
    if let Some(version) = target.version {
        command.env("VEZ_MANAGED_VERSION", version);
        if let Some((editor, profile)) = target.desktop {
            command.env("VEZ_MANAGED_EDITOR", editor);
            command.env("VEZ_MANAGED_PROFILE", profile);
        }
    } else {
        command.arg("--forward-console");
    }
    // No command interpreter, directory change or buffering of document output.
    Ok(command.args(args).status()?.code().unwrap_or(1))
}

fn main() {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match run(&args) {
        Ok(code) => process::exit(code),
        Err(err) => {
            let message = format!("Run Vez Setup to repair the installation. {err}");
            if args.iter().any(|arg| arg == "--json") {
                let report = json!({
                    "command": args.first().map(|arg| arg.to_string_lossy()),
                    "ok": false, "file": null, "result": null,
                    "diagnostics": [{"severity":"error", "message":message, "file":null,
                        "line":null, "column":null, "page":null}]
                });
                println!("{report}");
            } else {
                eprintln!("{message}");
            }
            process::exit(1);
        }
    }
}
