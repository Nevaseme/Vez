// SPDX-License-Identifier: GPL-3.0-or-later
//! Run the bundled compiler only on request. Output belongs to a fresh
//! temporary directory, never to the project's own target directory.
use anyhow::{Context as _, Result, ensure};
use serde::Deserialize;
use serde_json::Value;
use smol::{future, io::AsyncReadExt};
use std::{
    collections::{BTreeMap, HashMap},
    fmt::Write as _,
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
struct Event<'a> {
    #[serde(default, borrow)]
    name: std::borrow::Cow<'a, str>,
    ph: &'a str,
    #[serde(default)]
    pid: u64,
    tid: u64,
    #[serde(default)]
    ts: f64,
    #[serde(default)]
    dur: f64,
}

// Use the trace endpoint created by this child. The stdio-only mode can
// exit before its transport thread flushes the last (often large) packet.
fn trace_port(url: &str) -> Result<u16> {
    let port = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|p| *p > 0)
        .context("Invalid Tinymist trace address")?;
    Ok(port)
}

async fn receive_trace(out: impl smol::io::AsyncRead + Unpin) -> Result<Vec<u8>> {
    use smol::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let mut input = BufReader::new(out.take(8 << 20));
    loop {
        let mut header = String::new();
        ensure!(input.read_line(&mut header).await? > 0, "No Tinymist trace");
        let size = header
            .trim()
            .strip_prefix("Content-Length:")
            .context("Missing trace length")?
            .trim()
            .parse::<usize>()?;
        ensure!(size <= 8 << 20, "Invalid trace length");
        header.clear();
        ensure!(
            input.read_line(&mut header).await? > 0 && header.trim().is_empty(),
            "Invalid trace header"
        );
        let mut packet = vec![0; size];
        input.read_exact(&mut packet).await?;
        let msg = serde_json::from_slice::<Value>(&packet)?;
        let Some(url) = msg["result"]["tracingUrl"].as_str() else {
            continue;
        };
        let port = trace_port(url)?;
        // Tinymist's editor protocol requires the VS Code webview origin
        // scheme. Identify Vez explicitly. Connect only to the local compiler,
        // without proxy discovery, DNS, cookies, or redirects.
        let mut socket =
            smol::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).await?;
        socket.write_all(b"GET / HTTP/1.0\r\nHost: 127.0.0.1\r\nOrigin: vscode-webview://vez\r\nConnection: close\r\n\r\n").await?;
        let response = read_limited(socket, 64 << 20).await?;
        let start = response
            .windows(4)
            .position(|s| s == b"\r\n\r\n")
            .context("Missing trace response")?
            + 4;
        ensure!(
            response.starts_with(b"HTTP/1.0 200 ") || response.starts_with(b"HTTP/1.1 200 "),
            "Could not load Tinymist trace"
        );
        let mut response = response;
        response.drain(..start);
        return Ok(response);
    }
}

fn timings(trace: &[u8], ja: bool) -> Option<String> {
    let events: Vec<Event<'_>> = serde_json::from_slice(trace).ok()?;
    let mut stacks = HashMap::<_, Vec<_>>::new();
    let mut times = HashMap::new();
    for ev in events {
        let stack = stacks.entry((ev.pid, ev.tid)).or_default();
        let (name, elapsed) = match ev.ph {
            "B" => {
                stack.push((ev.name, ev.ts));
                continue;
            }
            "E" => {
                let Some((name, start)) = stack.pop() else {
                    continue;
                };
                (name, ev.ts - start)
            }
            "X" => (ev.name, ev.dur),
            _ => continue,
        };
        let (total, n) = times.entry(name).or_insert((0f64, 0usize));
        *total += elapsed;
        *n += 1;
    }
    let mut rows = times.into_iter().collect::<Vec<_>>();
    rows.sort_unstable_by(|(a, (x, _)), (b, (y, _))| y.total_cmp(x).then(a.cmp(b)));
    let mut report = if ja {
        "合計時間 (ms)      実行回数    処理名（子処理の時間を含む）\n"
    } else {
        "Inclusive time (ms)    Calls    Operation\n"
    }
    .to_owned();
    for (name, (us, n)) in rows {
        writeln!(report, "{:19.3} {n:8}    {name}", us / 1000.).ok()?;
    }
    Some(report)
}

async fn read_limited(pipe: impl smol::io::AsyncRead + Unpin, limit: u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    pipe.take(limit + 1).read_to_end(&mut data).await?;
    ensure!(data.len() as u64 <= limit, "Tinymist report is too large");
    Ok(data)
}

pub(super) async fn run(binary: &Path, mode: &str, data: &Value) -> Result<String> {
    let ja = data["japanese"] == true;
    let root = data["root"].as_str().context("Missing project root")?;
    let file = data["main"]
        .as_str()
        .or_else(|| data["file"].as_str())
        .context("Missing source")?;
    let dirty = data["dirtyFiles"].as_array().is_some_and(|paths| {
        paths
            .iter()
            .filter_map(Value::as_str)
            .any(|p| p == file || (cfg!(windows) && p.eq_ignore_ascii_case(file)))
    });
    ensure!(
        data["dirty"] != true && !dirty,
        "{}",
        if ja {
            "先に原稿を保存してください。"
        } else {
            "Save the document first."
        }
    );
    let dir = tempfile::tempdir()?;
    let mut cmd = smol::process::Command::new(binary);
    #[cfg(windows)]
    {
        use smol::process::windows::CommandExt as _;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    match mode {
        "tm-profile" => {
            cmd.args(["trace-lsp", "--rpc-kind", "http"]);
            let options = &data["compiler"];
            if options["system"] == false {
                cmd.arg("--ignore-system-fonts");
            }
            if let Some(fonts) = options["fonts"].as_array() {
                for path in fonts
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    let path = Path::new(root).join(path.replace("$root", root));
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
        }
        "tm-test" => {
            cmd.args(["test", "--coverage", "--print-coverage", "full"]);
        }
        "tm-cov" => {
            cmd.arg("cov");
        }
        _ => anyhow::bail!("Unknown compiler report"),
    }
    let start = Instant::now();
    let mut child = cmd
        .arg("--root")
        .arg(root)
        .arg(file)
        .current_dir(dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let out = child.stdout.take().context("Missing compiler output")?;
    let err = child
        .stderr
        .take()
        .context("Missing compiler diagnostics")?;
    let read = async {
        let stdout = async {
            if mode == "tm-profile" {
                let data = receive_trace(out).await;
                // Tinymist keeps this endpoint alive for more clients. We
                // only need one response. Reap it before deleting its cwd.
                let _ = child.kill();
                let status = child.status().await?;
                return Ok::<_, anyhow::Error>((status, data));
            }
            let bytes = read_limited(out, 64 << 20).await?;
            Ok((child.status().await?, Ok(bytes)))
        };
        let ((status, bytes), err) = future::try_zip(stdout, read_limited(err, 8 << 20)).await?;
        let data = bytes.map_err(|error| {
            let log = String::from_utf8_lossy(&err);
            if log.trim().is_empty() {
                error
            } else {
                error.context(log.trim().lines().last().unwrap_or_default().to_owned())
            }
        })?;
        Ok::<_, anyhow::Error>((status, data, err))
    };
    let (status, stdout, stderr) = future::or(read, async {
        smol::Timer::after(Duration::from_secs(90)).await;
        anyhow::bail!(
            "{}",
            if ja {
                "Tinymist が時間内に応答しませんでした。"
            } else {
                "Tinymist timed out."
            }
        )
    })
    .await?;
    if mode == "tm-profile" {
        let ms = start.elapsed().as_millis();
        let heading = if ja {
            format!("起動を含む組版時間   {ms} ms\n")
        } else {
            format!("Compilation time including startup   {ms} ms\n")
        };
        return Ok(heading
            + &timings(&stdout, ja).unwrap_or_else(|| {
                if ja {
                    "処理ごとの時間を取得できませんでした。"
                } else {
                    "Tinymist did not return a complete breakdown."
                }
                .to_owned()
            }));
    }
    let mut report = regex::Regex::new(r"\x1B\[[0-9;]*m")?
        .replace_all(&String::from_utf8_lossy(&stderr), "")
        .into_owned();
    writeln!(report, "\n{}", String::from_utf8_lossy(&stdout))?;
    let cov = dir.path().join("target/coverage.json");
    if status.success() && cov.is_file() {
        let bytes = read_limited(smol::fs::File::open(cov).await?, 16 << 20).await?;
        let files: BTreeMap<String, Vec<Value>> = serde_json::from_slice(&bytes)?;
        for (file, ranges) in files {
            writeln!(report, "{file}")?;
            if ranges.is_empty() {
                writeln!(
                    report,
                    "  {}",
                    if ja {
                        "計測対象の式はありません。"
                    } else {
                        "No instrumented expressions"
                    }
                )?;
            }
            for range in ranges {
                writeln!(report, "  {range}")?;
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn interleaved_threads_and_utf8_packets() {
        let trace = json!([
            {"ph":"B","name":"compile","ts":0,"tid":1},
            {"ph":"B","name":"layout","ts":60,"tid":2},
            {"ph":"E","ts":1200,"tid":1},
            {"ph":"E","ts":2100,"tid":2},
            {"ph":"X","name":"日本語","tid":1,"dur":500}
        ]);
        let data = trace.to_string();
        let s = timings(data.as_bytes(), false).unwrap();
        assert!(s.contains("1.200") && s.contains("2.040") && s.contains("日本語"));
        assert!(s.find("layout").unwrap() < s.find("compile").unwrap());
        assert!(timings(&data.as_bytes()[..data.len() - 1], false).is_none());
    }

    #[test]
    fn trace_only_accepts_the_childs_local_endpoint() {
        assert_eq!(trace_port("http://127.0.0.1:53210").unwrap(), 53210);
        for invalid in [
            "http://example.com:9000",
            "http://127.0.0.1:1/path",
            "http://127.0.0.1:0",
        ] {
            assert!(trace_port(invalid).is_err());
        }
    }

    #[test]
    fn never_profile_an_unsaved_chapter_or_root() {
        for (dirty, paths) in [(true, vec![]), (false, vec!["main.typ"])] {
            let data = json!({"root":"project","file":"chapter.typ","main":"main.typ","dirty":dirty,"dirtyFiles":paths});
            let error = smol::block_on(run(Path::new("absent"), "tm-profile", &data)).unwrap_err();
            assert_eq!(error.to_string(), "Save the document first.");
        }
    }

    #[test]
    #[ignore = "runs with the bundled Tinymist during packaging"]
    fn bundled_compiler_reports() -> Result<()> {
        let binary = std::env::var_os("VEZ_TEST_TINYMIST").context("Missing test compiler")?;
        let binary = Path::new(&binary);
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let file = root.join("資料 A.typ");
        std::fs::write(&file, "= Example\nSample")?;
        let data = json!({"file":file,"root":root,"compiler":{"fonts":["$root"],"inputs":{"example":"two words"}}});
        fn assert_send<T: Send>(task: T) -> T {
            task
        }
        let get = |mode| smol::block_on(assert_send(run(binary, mode, &data)));
        let trace = get("tm-profile")?;
        assert!(
            trace.contains("Inclusive time") && trace.contains("compile"),
            "{trace}"
        );
        let cov = get("tm-cov")?;
        assert!(cov.contains("資料 A.typ"), "{cov}");
        let tests = get("tm-test")?;
        assert!(
            tests.contains("coverage") && !tests.contains('\x1b'),
            "{tests}"
        );
        assert!(!root.join("target").exists());
        Ok(())
    }
}
