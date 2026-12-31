// SPDX-License-Identifier: GPL-3.0-or-later
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn install(root: &Path, registry: &str, id: &str, src: &str) -> Result<PathBuf> {
    let (ns, name) = id.split_once('/').unwrap();
    let dir = root.join(registry).join(ns).join(name).join("1.0.0");
    fs::create_dir_all(dir.join("code"))?;
    fs::write(
        dir.join("typst.toml"),
        format!("[package]\nname=\"{name}\"\nversion=\"1.0.0\"\nentrypoint=\"code/main.typ\"\n"),
    )?;
    fs::write(dir.join("code/main.typ"), src)?;
    Ok(dir)
}

fn check(root: &Path, exe: Option<&Path>, code: i32) -> Result<Value> {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_vez"));
    cmd.current_dir(root).args([
        "check",
        "main.typ",
        "--package-path",
        "local",
        "--package-cache-path",
        "cache",
        "--json",
    ]);
    if let Some(exe) = exe {
        cmd.arg("--tinymist").arg(exe);
    } else {
        cmd.arg("--source-only");
    }
    let result = cmd.output()?;
    assert_eq!(
        result.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    Ok(serde_json::from_slice(&result.stdout)?)
}

fn project(root: &Path) -> Result<PathBuf> {
    fs::write(
        root.join("main.typ"),
        "#import \"@local/outer:1.0.0\": result\n#assert(result == 42)\nDone",
    )?;
    let dir = install(
        root,
        "local",
        "local/outer",
        "#import \"helper.typ\": result",
    )?;
    fs::write(
        dir.join("code/helper.typ"),
        "#import \"@preview/inner:1.0.0\": value\n#let result = value + 1",
    )?;
    // An unused template or example must not force an unrelated download.
    fs::write(
        dir.join("example.typ"),
        "#import \"@preview/unrelated:1.0.0\": *",
    )?;
    install(root, "cache", "preview/inner", "#let value = 41")
}

#[test]
fn transitive_offline_inputs_and_changes() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let inner = project(root)?;
    let first = check(root, None, 0)?;
    assert_eq!(
        first["conditions"]["packageDigests"]
            .as_object()
            .unwrap()
            .len(),
        2
    );
    assert!(!first.to_string().contains(root.to_str().unwrap()));
    let opts = json!({"packagePath":"local","packageCachePath":"cache","inputs":{}});
    let current = vez_core::check(
        root,
        &root.join("main.typ"),
        &opts,
        &Default::default(),
        None,
    )?;
    assert_eq!(first, current);
    fs::write(inner.join("data.csv"), "a,b\n1,2")?;
    assert!(vez_core::revalidate_with(root, &opts, &first).is_err());
    assert_ne!(first["revision"], check(root, None, 0)?["revision"]);
    fs::write(inner.join("typst.toml"), "[package]\nname=\"oops\"")?;
    let incomplete = check(root, None, 3)?;
    assert_eq!(
        incomplete["diagnostics"][0]["code"],
        "VEZ_PACKAGE_UNAVAILABLE"
    );
    assert_eq!(
        incomplete["diagnostics"][0]["requiredBy"],
        "@local/outer:1.0.0"
    );
    Ok(())
}

#[test]
fn invalid_package_inputs_never_run_a_compiler() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let inner = project(root)?;
    fs::write(inner.join("code/main.typ"), "#import sys.inputs.unknown: *")?;
    let report = check(root, Some(&root.join("main.typ")), 3)?;
    assert_eq!(report["coverage"]["compile"], "unverifiable");
    for hidden in [
        "#eval(sys.inputs.body, mode: \"markup\")",
        "#let f = std.eval\n#f(\"1\")",
    ] {
        fs::write(root.join("main.typ"), hidden)?;
        let report = check(root, Some(&root.join("main.typ")), 3)?;
        assert_eq!(report["unresolved"][0]["value"], "eval");
    }
    for id in [
        "@preview/unknown:1.0.0",
        "@preview/../outside:1.0.0",
        "@local/outer:latest",
    ] {
        fs::write(root.join("main.typ"), format!("#import \"{id}\": *"))?;
        let r = check(root, Some(&root.join("main.typ")), 3)?;
        assert_eq!(r["diagnostics"][0]["code"], "VEZ_PACKAGE_UNAVAILABLE");
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn linked_package_content_is_not_read() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let inner = project(root)?;
    std::os::unix::fs::symlink(root.join("main.typ"), inner.join("secret"))?;
    check(root, None, 3)?;
    Ok(())
}

#[test]
#[ignore = "uses the pinned Tinymist"]
fn compile_from_staged_registry_without_touching_the_cache() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let exe = PathBuf::from(std::env::var_os("VEZ_TEST_TINYMIST").unwrap());
    let dir = project(root)?;
    let r = check(root, Some(&exe), 0)?;
    assert_eq!(r["success"], true);
    let candidate = dir.join("not-an-output.pdf");
    let error = vez_core::export(
        root,
        &root.join("main.typ"),
        &json!({"packagePath":"local","packageCachePath":"cache"}),
        &exe,
        &candidate,
    )
    .unwrap_err();
    assert!(error.to_string().contains("package dependency"));
    assert!(!candidate.exists());
    assert_eq!(fs::read_dir(&dir)?.count(), 2);
    assert!(!root.join("main.pdf").exists());
    fs::write(dir.join("code/main.typ"), "#let value = 1")?;
    let r = check(root, Some(&exe), 1)?;
    assert_eq!(r["success"], false);
    let _ = install(root, "local", "preview/inner", "#let value = 41")?;
    check(root, Some(&exe), 0)?;
    Ok(())
}
