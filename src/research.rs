// SPDX-License-Identifier: GPL-3.0-or-later
//! Optional workers only receive the data a writer chose, never a document path.
use super::{compiler, preview_root};
use anyhow::{Context as _, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
};

#[cfg(windows)]
fn python() -> Result<PathBuf> {
    super::research_windows::installed()?.context("Missing isolated CPython.")
}
#[cfg(unix)]
fn python() -> Result<PathBuf> {
    for minor in [14, 13, 12] {
        for bin in [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/usr/bin",
            &format!("/Library/Frameworks/Python.framework/Versions/3.{minor}/bin"),
        ] {
            let p = Path::new(bin).join(format!("python3.{minor}"));
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    bail!(
        "Install CPython 3.12–3.14 to use optional tools. / 追加機能にはCPython 3.12〜3.14が必要です。"
    )
}

pub async fn worker(
    script: String,
    lock: &str,
    feature: &str,
    action: &str,
    data: &Value,
) -> Result<Value> {
    let exe = python()?;
    invoke(
        compiler::command(&exe),
        &exe,
        &script,
        lock,
        feature,
        action,
        data,
    )
    .await
}
pub(super) async fn invoke(
    mut cmd: smol::process::Command,
    exe: &Path,
    script: &str,
    lock: &str,
    feature: &str,
    action: &str,
    data: &Value,
) -> Result<Value> {
    use smol::{
        future::{or, try_zip},
        io::AsyncWriteExt,
    };
    let mut input = lock.trim().replace('\n', "|");
    input.push('\n');
    if action == "run" {
        if feature == "rdkit" {
            input += &data.to_string();
        } else {
            B64.encode_string(serde_json::to_vec(data)?, &mut input);
        }
        input.push('\n');
    }
    // A stable trusted directory even on systems with multiple drives.
    cmd.current_dir(exe.parent().context("Missing interpreter directory")?)
        .args([
            "-I", "-S", "-B", "-X", "utf8", "-c", script, feature, action,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    let pid = child.id();
    let mut stdin = child.stdin.take().context("Missing input pipe")?;
    let stdout = child.stdout.take().context("Missing output pipe")?;
    let stderr = child.stderr.take().context("Missing error pipe")?;
    let run = async move {
        let send = async move {
            stdin.write_all(input.as_bytes()).await?;
            stdin.flush().await?;
            drop(stdin);
            Ok::<_, anyhow::Error>(())
        };
        let (_, (out, err)) = try_zip(
            send,
            try_zip(
                compiler::read_limited(stdout, 24 << 20),
                compiler::read_limited(stderr, 128 << 10),
            ),
        )
        .await?;
        let status = child.status().await?;
        ensure!(
            status.success(),
            "{}",
            String::from_utf8_lossy(&err)
                .lines()
                .last()
                .unwrap_or("Research tool failed")
        );
        let result: Value = serde_json::from_slice(&out)?;
        if let Some(error) = result["error"].as_str() {
            bail!("{}", error);
        }
        Ok(result)
    };
    let timeout = async {
        smol::Timer::after(std::time::Duration::from_secs(if action == "install" {
            360
        } else {
            45
        }))
        .await;
        bail!("Timed out. / 処理がタイムアウトしました。")
    };
    if action == "run" {
        or(run, or(timeout, watch_memory(pid, 512 << 20))).await
    } else {
        or(run, timeout).await
    }
}

// The worker is kill-on-drop. Only sample during an explicit computation,
// after short-lived jobs have had time to finish. Do not inspect its threads,
// environment or command line, or charge reserved address space on Unix.
async fn watch_memory(id: u32, limit: u64) -> Result<Value> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let pid = Pid::from_u32(id);
    let mut system = System::new();
    loop {
        smol::Timer::after(std::time::Duration::from_millis(200)).await;
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing().without_tasks().with_memory(),
        );
        if let Some(worker) = system.process(pid) {
            // sysinfo reports PrivateUsage (committed bytes) on Windows.
            let bytes = if cfg!(windows) {
                worker.virtual_memory()
            } else {
                worker.memory()
            };
            ensure!(
                bytes <= limit,
                "Calculation exceeded its memory limit. / 計算のメモリ使用量が上限を超えました。"
            );
        }
    }
}

const DICT: &str = include_str!("chemical_names.tsv");
pub fn names(input: &str) -> Option<(&'static str, &'static str)> {
    // Fold full-width ASCII for dictionary lookup only. SMILES and unknown
    // names are case-sensitive user data and must survive a miss unchanged.
    let key = input.trim();
    let folded;
    let key = if key.contains('\u{3000}') || key.chars().any(|c| ('！'..='～').contains(&c)) {
        folded = key
            .chars()
            .map(|c| match c {
                '！'..='～' => (c as u32 - 0xfee0) as u8 as char,
                '\u{3000}' => ' ',
                _ => c,
            })
            .collect::<String>();
        &folded
    } else {
        key
    };
    DICT.lines().find_map(|line| {
        let mut fields = line.split('\t');
        let smiles = fields.next()?;
        let en = fields.clone().nth(1)?;
        fields
            .any(|s| s.eq_ignore_ascii_case(key))
            .then_some((smiles, en))
    })
}
pub fn query(input: &str) -> Result<String> {
    let name = names(input).map_or(input.trim(), |(_, en)| en);
    ensure!(
        !name.is_empty()
            && name.chars().count() <= 120
            && name.chars().any(char::is_alphabetic)
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || " ,()-'".contains(c)),
        "Enter one name. / 物質名を1件入力してください。"
    );
    Ok(name.to_owned())
}
pub fn smiles(input: &str) -> Result<&str> {
    let input = input.trim();
    let value = names(input).map_or(input, |(s, _)| s);
    ensure!(
        !matches!(value.to_ascii_lowercase().as_str(), "xylene" | "propanol"),
        "Select an isomer. / 異性体を指定してください。"
    );
    ensure!(
        !value.is_empty()
            && value.len() <= 256
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || br"@+-=/\#:.%[]()*$~".contains(&b)),
        "Enter a known name or SMILES. / 辞書にある名前かSMILESを入力してください。"
    );
    Ok(value)
}
pub fn molecule(func: &str, input: &str, style: &str, color: bool) -> Result<String> {
    let literal = |s: &str| -> Result<String> { Ok(json!(smiles(s)?).to_string()) };
    let expression = match func {
        "reaction" => {
            let (a, b) = input.split_once(">>").context("CCO>>CC=O")?;
            let side = |s: &str| -> Result<String> {
                let parts = s
                    .split('.')
                    .map(smiles)
                    .collect::<Result<Vec<_>>>()?
                    .into_iter()
                    .flat_map(|s| s.split('.'))
                    .map(|m| Ok(format!("mol({})", literal(m)?)))
                    .collect::<Result<Vec<_>>>()?;
                ensure!(parts.len() <= 8, "Up to 8 molecules per side");
                Ok(parts.join(", [+], "))
            };
            let args = if style == "equilibrium" {
                r#"kind: "equilibrium""#
            } else {
                ""
            };
            format!("{}, rxn-arrow({args}), {}", side(a)?, side(b)?)
        }
        "molecule-grid" => {
            let rows = input
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(literal)
                .collect::<Result<Vec<_>>>()?;
            ensure!(
                (2..=12).contains(&rows.len()),
                "Enter 2–12 molecules, one per line."
            );
            format!(
                "columns: 2, ..({}).map(s => mol(s, label: [#mol-formula(s) · #calc.round(mol-weight(s), digits: 2) g/mol]))",
                rows.join(", ")
            )
        }
        "smiles" => {
            let mut args = literal(input)?;
            if matches!(style, "acs" | "nature" | "rsc" | "wiley") {
                args += &format!(", style: \"{style}\"");
            }
            if color {
                args += ", color: true";
            }
            args
        }
        "mol-formula" | "mol-weight" => literal(input)?,
        _ => bail!("Unknown molecule format"),
    };
    Ok(format!("#{func}({expression})"))
}

pub fn read_data(file: &Path) -> Result<Value> {
    use std::io::Read;
    const MAX: u64 = 16 << 20;
    let f = fs::File::open(file)?;
    ensure!(
        f.metadata()?.is_file() && f.metadata()?.len() <= MAX,
        "Select a file up to 16 MiB."
    );
    let mut bytes = Vec::new();
    f.take(MAX + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX, "File too large");
    let ext = file
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "xlsx" | "xls" | "xlsb" | "ods" | "mat") {
        Ok(json!({"file":B64.encode(bytes),"ext":ext}))
    } else {
        Ok(json!({"data":String::from_utf8(bytes)?.trim_start_matches('\u{feff}')}))
    }
}

pub fn thumbnail(encoded: &str) -> Result<image::RgbaImage> {
    use image::{ImageFormat, ImageReader};
    use std::io::Cursor;
    ensure!(encoded.len() <= 8 << 20, "Preview too large");
    let bytes = B64.decode(encoded)?;
    let (w, h) =
        ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png).into_dimensions()?;
    ensure!(
        (1..=2048).contains(&w)
            && (1..=2048).contains(&h)
            && u64::from(w) * u64::from(h) <= 1_500_000,
        "Invalid result preview"
    );
    Ok(image::load_from_memory_with_format(&bytes, ImageFormat::Png)?.into_rgba8())
}

pub fn save_figure(
    root: &Path,
    file: &Path,
    folder: &str,
    at_root: bool,
    svg: &str,
    prefix: &str,
    dirty: &[PathBuf],
) -> Result<String> {
    ensure!(
        matches!(prefix, "figure" | "structure"),
        "Invalid figure kind"
    );
    let parent = file.parent().context("Missing file folder")?;
    ensure!(
        root.is_absolute() && preview_root::plain(root, parent) && parent.is_dir(),
        "Invalid project folder"
    );
    let mut dest = super::writing_assets::image_dir(if at_root { root } else { parent }, folder)?;
    ensure!(svg.len() <= 8 << 20 && svg.contains("<svg"), "Invalid SVG");
    dest.push(format!(
        "{prefix}-{:.20}.svg",
        format!("{:x}", Sha256::digest(svg.as_bytes()))
    ));
    ensure!(
        !dirty
            .iter()
            .any(|p| p == &dest
                || cfg!(windows) && p.as_os_str().eq_ignore_ascii_case(dest.as_os_str())),
        "The figure has unsaved edits."
    );
    if dest.try_exists()? {
        ensure!(
            preview_root::plain(root, &dest)
                && dest.is_file()
                && dest.metadata()?.len() == svg.len() as u64
                && fs::read(&dest)? == svg.as_bytes(),
            "The file already exists."
        );
    } else {
        let mut output = fs::File::create_new(&dest)?;
        if let Err(e) = output
            .write_all(svg.as_bytes())
            .and_then(|_| output.flush())
        {
            drop(output);
            let _ = fs::remove_file(&dest);
            return Err(e.into());
        }
    }
    let rel = if at_root {
        format!("/{}", dest.strip_prefix(root)?.display())
    } else {
        dest.strip_prefix(parent)?.display().to_string()
    };
    Ok(format!("#image({})", json!(rel.replace('\\', "/"))))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_watch_is_scoped_to_the_requested_process() {
        let error = smol::block_on(smol::future::or(
            watch_memory(std::process::id(), 1),
            async {
                smol::Timer::after(std::time::Duration::from_secs(3)).await;
                bail!("No sample")
            },
        ))
        .unwrap_err();
        assert!(error.to_string().contains("memory limit"), "{error}");
    }

    #[test]
    fn names_and_reactions() -> Result<()> {
        assert_eq!(query("エタノール")?, "ethanol");
        assert_eq!(query("２－プロパノール")?, "2-propanol");
        assert_eq!(smiles("ＤＭＳＯ")?, smiles("DMSO")?);
        assert_eq!(query("辞書外の物質名")?, "辞書外の物質名");
        assert!(smiles("ＣＣＯ").is_err());
        let mut seen = std::collections::HashSet::new();
        for row in DICT.lines() {
            let fields: Vec<_> = row.split('\t').collect();
            for alias in &fields[1..] {
                assert!(seen.insert(alias.to_ascii_lowercase()), "{alias}");
                assert_eq!(names(alias), Some((fields[0], fields[2])));
            }
        }
        assert_eq!(smiles("エタノール")?, smiles("ETHANOL")?);
        assert!(query("some/path").is_err());
        assert!(molecule("reaction", "CCO>>CC=O", "equilibrium", false)?.contains("rxn-arrow"));
        assert!(molecule("molecule-grid", "水\nCCO", "", false)?.contains("mol-weight"));
        assert!(molecule("smiles", r#"C")#read("x"#, "", false).is_err());
        Ok(())
    }
    #[test]
    fn figures_stay_local_and_reuse_identical_data() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let file = root.join("main.typ");
        let save = |folder| save_figure(root, &file, folder, true, "<svg/>", "figure", &[]);
        assert!(save("../other").is_err());
        assert_eq!(save("img")?, save("img")?);
        assert_eq!(fs::read_dir(root.join("img"))?.count(), 1);
        Ok(())
    }
}
