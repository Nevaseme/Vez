// SPDX-License-Identifier: GPL-3.0-or-later
//! Native desktop downloads are selected from a single GitHub release and
//! verified before becoming visible. Never replace a running application.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use smol::io::{AsyncRead, AsyncReadExt};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

pub const FEED: &str = "https://api.github.com/repos/Nevaseme/Vez/releases/latest";
const REPO: &str = "https://github.com/Nevaseme/Vez";

#[derive(Debug)]
pub struct Download {
    pub version: String,
    pub url: String,
    name: String,
    size: u64,
    digest: String,
}

pub fn filename(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("macos", "aarch64") => Some("Vez-macos-arm64.dmg"),
        ("macos", "x86_64") => Some("Vez-macos-x86_64.dmg"),
        ("linux", "x86_64") => Some("Vez-linux-x86_64.tar.gz"),
        _ => None,
    }
}

fn numbers(value: &str) -> Option<[u32; 3]> {
    let mut parts = value.split('.');
    let mut result = [0; 3];
    for part in &mut result {
        let n = parts.next()?;
        if !n.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *part = n.parse().ok()?;
    }
    parts.next().is_none().then_some(result)
}

pub fn select(data: &Value, current: &str, os: &str, arch: &str) -> Result<Option<Download>> {
    let name = filename(os, arch).context("Unsupported target")?;
    let version = data["name"]
        .as_str()
        .and_then(|s| s.strip_prefix("Vez "))
        .context("Missing Vez version")?;
    let remote = numbers(version).context("Invalid Vez version")?;
    let tag = data["tag_name"].as_str().context("Missing tag")?;
    let (zed, run) = tag
        .strip_prefix('v')
        .and_then(|s| s.split_once("-r"))
        .context("Invalid tag")?;
    ensure!(
        numbers(zed).is_some()
            && !run.is_empty()
            && run.bytes().all(|c| c.is_ascii_digit())
            && data["immutable"] == true
            && data["draft"] == false
            && data["prerelease"] == false
            && data["html_url"] == format!("{REPO}/releases/tag/{tag}"),
        "Invalid release origin"
    );
    if remote <= numbers(current).context("Invalid installed version")? {
        return Ok(None);
    }
    let mut matches = data["assets"]
        .as_array()
        .context("Missing assets")?
        .iter()
        .filter(|a| a["name"] == name);
    let asset = matches.next().context("Not published for this system")?;
    let url = format!("{REPO}/releases/download/{tag}/{name}");
    let size = asset["size"].as_u64().context("Missing size")?;
    let digest = asset["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .context("Missing checksum")?;
    ensure!(
        matches.next().is_none()
            && asset["browser_download_url"] == url
            && (1..=1 << 30).contains(&size)
            && digest.len() == 64
            && digest.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid download information"
    );
    Ok(Some(Download {
        version: version.to_owned(),
        url,
        name: name.to_owned(),
        size,
        digest: digest.to_ascii_lowercase(),
    }))
}

impl Download {
    pub async fn save(&self, dir: &Path, mut input: impl AsyncRead + Unpin) -> Result<PathBuf> {
        ensure!(
            dir.is_absolute() && dir.is_dir(),
            "Missing download directory"
        );
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        let mut hash = Sha256::new();
        let mut remaining = self.size;
        let mut buffer = vec![0; 64 << 10];
        loop {
            let n = input.read(&mut buffer).await?;
            if n == 0 {
                break;
            }
            remaining = remaining
                .checked_sub(n as u64)
                .context("Download exceeded the advertised size")?;
            hash.update(&buffer[..n]);
            file.write_all(&buffer[..n])?;
        }
        ensure!(
            remaining == 0 && format!("{:x}", hash.finalize()) == self.digest,
            "Download checksum mismatch"
        );
        file.as_file().sync_all()?;
        let path = dir.join(
            self.name
                .replacen("Vez-", &format!("Vez-{}-", self.version), 1),
        );
        file.persist_noclobber(&path)?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release() -> Value {
        json!({"name":"Vez 0.10.1","tag_name":"v1.33.0-r40","immutable":true,"draft":false,"prerelease":false,
            "html_url":"https://github.com/Nevaseme/Vez/releases/tag/v1.33.0-r40",
            "assets":[{"name":"Vez-linux-x86_64.tar.gz","size":4,
              "digest":format!("sha256:{:x}",Sha256::digest(b"test")),
              "browser_download_url":"https://github.com/Nevaseme/Vez/releases/download/v1.33.0-r40/Vez-linux-x86_64.tar.gz"}]})
    }

    #[test]
    fn trust_origin_version_target_and_unique_asset() -> Result<()> {
        assert_eq!(filename("macos", "aarch64"), Some("Vez-macos-arm64.dmg"));
        assert!(select(&release(), "0.10.2", "linux", "x86_64")?.is_none());
        assert!(select(&release(), "0.10.0", "macos", "x86_64").is_err());
        for immutable in [Value::Null, Value::Bool(false)] {
            let mut data = release();
            data["immutable"] = immutable;
            assert!(select(&data, "0.9.9", "linux", "x86_64").is_err());
        }
        let mut data = release();
        data["assets"][0]["browser_download_url"] =
            json!("https://example.org/Vez-linux-x86_64.tar.gz");
        assert!(select(&data, "0.9.9", "linux", "x86_64").is_err());
        let mut data = release();
        data["assets"]
            .as_array_mut()
            .unwrap()
            .push(release()["assets"][0].clone());
        assert!(select(&data, "0.9.9", "linux", "x86_64").is_err());
        Ok(())
    }

    #[test]
    fn bad_download_or_existing_destination_never_replaced() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let asset = select(&release(), "0.9.9", "linux", "x86_64")?.unwrap();
        for bytes in [b"tes".as_slice(), b"test!", b"fail"] {
            assert!(smol::block_on(asset.save(tmp.path(), bytes)).is_err());
            assert_eq!(std::fs::read_dir(tmp.path())?.count(), 0);
        }
        let path = smol::block_on(asset.save(tmp.path(), &b"test"[..]))?;
        std::fs::write(&path, b"already here")?;
        assert!(smol::block_on(asset.save(tmp.path(), &b"test"[..])).is_err());
        assert_eq!(std::fs::read(path)?, b"already here");
        Ok(())
    }
}
