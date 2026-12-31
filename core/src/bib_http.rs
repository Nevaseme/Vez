// SPDX-License-Identifier: GPL-3.0-or-later
//! The only network transport used by the standalone CLI. Never use a project
//! executable, shell, curlrc, cookies, redirects, or a user-provided endpoint.
use crate::compiler;
use anyhow::{Context, Result, bail, ensure};
use smol::{Timer, future, io::AsyncWriteExt};
use std::{
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(super) enum Service {
    Crossref,
    OpenAlex,
    PubMed,
    Arxiv,
}

impl Service {
    fn endpoint(self) -> &'static str {
        match self {
            Self::Crossref => "https://api.crossref.org/works",
            Self::OpenAlex => "https://api.openalex.org/works/https://doi.org/",
            Self::PubMed => {
                "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esummary.fcgi?db=pubmed&retmode=json&id="
            }
            Self::Arxiv => "https://export.arxiv.org/api/query?id_list=",
        }
    }
    fn delay(self) -> Duration {
        match self {
            Self::Arxiv => Duration::from_secs(3),
            Self::Crossref => Duration::from_secs(1),
            _ => Duration::from_millis(500),
        }
    }
}

#[cfg(windows)]
fn executable() -> Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    }
    let mut buf = [0u16; 1024];
    // SAFETY: the buffer holds the supplied number of UTF-16 code units.
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    ensure!(len > 0 && len < buf.len(), "System directory unavailable");
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&buf[..len])).join("curl.exe"))
}

#[cfg(not(windows))]
fn executable() -> Result<PathBuf> {
    Ok(PathBuf::from("/usr/bin/curl"))
}

pub(super) trait Fetch {
    fn fetch(
        &mut self,
        service: Service,
        suffix: &str,
        deadline: Instant,
    ) -> Result<Option<Vec<u8>>>;
}

#[derive(Default)]
pub(super) struct Client {
    next: [Option<Instant>; 4],
    #[cfg(test)]
    pub(super) loopback: Option<u16>,
}

impl Fetch for Client {
    fn fetch(
        &mut self,
        service: Service,
        suffix: &str,
        deadline: Instant,
    ) -> Result<Option<Vec<u8>>> {
        let next = &mut self.next[service as usize];
        if let Some(start) = *next {
            ensure!(start < deadline, "Rate limit");
            std::thread::sleep(start.saturating_duration_since(Instant::now()));
        }
        let binary = executable()?;
        ensure!(binary.is_file(), "System curl unavailable");
        let url = format!("{}{suffix}", service.endpoint());
        let protocol = "=https";
        #[cfg(test)]
        let (url, protocol) = if let Some(port) = self.loopback {
            (
                format!(
                    "http://127.0.0.1:{port}/{}",
                    url.strip_prefix("https://").unwrap()
                ),
                "=http",
            )
        } else {
            (url, protocol)
        };
        ensure!(
            url.is_ascii()
                && !url
                    .bytes()
                    .any(|b| b <= b' ' || matches!(b, b'"' | b'\\' | 127)),
            "Invalid query"
        );
        let remaining = deadline.saturating_duration_since(Instant::now());
        ensure!(!remaining.is_zero(), "Request timeout");
        *next = Some(Instant::now() + service.delay());
        let mut request = compiler::command(&binary);
        request
            .current_dir(binary.parent().context("Missing system directory")?)
            .env_clear()
            .stdin(Stdio::piped())
            .stderr(Stdio::null())
            .args([
                "--disable",
                "--silent",
                "--globoff",
                "--proto",
                protocol,
                "--max-time",
                "10",
                "--max-filesize",
                "2097152",
                "--user-agent",
                concat!(
                    "Vez/",
                    env!("CARGO_PKG_VERSION"),
                    " (bibliographic verification)"
                ),
                "--write-out",
                r"\n%{http_code}",
                "--config",
                "-",
            ]);
        #[cfg(windows)]
        if let Some(root) = binary.parent().and_then(|dir| dir.parent()) {
            request.env("SystemRoot", root);
        }
        smol::block_on(future::race(
            async {
                let mut child = request.spawn()?;
                // Do not put search terms into process listings.
                let mut stdin = child.stdin.take().context("Missing stdin")?;
                stdin
                    .write_all(format!("url = \"{url}\"\n").as_bytes())
                    .await?;
                stdin.close().await?;
                drop(stdin);
                let mut bytes = compiler::read_limited(
                    child.stdout.take().context("Missing stdout")?,
                    (2 << 20) + 4,
                )
                .await?;
                let code = child.status().await?;
                ensure!(code.success(), "Request failed {code}");
                let n = bytes.len().checked_sub(4).context("Missing status code")?;
                match &bytes[n..] {
                    b"\n404" => Ok(None),
                    b"\n200" => {
                        bytes.truncate(n);
                        Ok(Some(bytes))
                    }
                    _ => bail!("Unexpected service response"),
                }
            },
            async {
                Timer::after(remaining).await;
                bail!("Request timeout")
            },
        ))
    }
}
