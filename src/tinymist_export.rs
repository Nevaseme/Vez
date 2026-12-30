// SPDX-License-Identifier: GPL-3.0-or-later
//! Publish only complete exports. Decode one page at a time to a staging file.
use super::preview_root;
use anyhow::{Context as _, Result, ensure};
use base64::{engine::general_purpose::STANDARD, read::DecoderReader};
use serde_json::Value;
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};

pub fn extension(command: &str) -> Result<&'static str> {
    Ok(match command {
        "tinymist.exportPdf" => "pdf",
        "tinymist.exportText" => "txt",
        "tinymist.exportMarkdown" => "md",
        "tinymist.exportTeX" => "tex",
        "tinymist.exportHtml" => "html",
        "tinymist.exportPng" => "png",
        "tinymist.exportSvg" => "svg",
        "tinymist.exportQuery" => "json",
        "tinymist.exportBundle" => "zip",
        _ => anyhow::bail!("Unknown export format"),
    })
}

fn write_page(file: &mut fs::File, row: Value, ext: &str) -> Result<()> {
    let encoded = row["data"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("No export data")?;
    let mut decoder = DecoderReader::new(encoded.as_bytes(), &STANDARD);
    let signature: &[u8] = match ext {
        "pdf" => b"%PDF-",
        "png" => b"\x89PNG\r\n\x1a\n",
        _ => b"",
    };
    let mut header = [0u8; 8];
    decoder.read_exact(&mut header[..signature.len()])?;
    ensure!(
        &header[..signature.len()] == signature,
        "Invalid {ext} data"
    );
    let mut output = io::BufWriter::with_capacity(64 * 1024, file);
    output.write_all(signature)?;
    ensure!(io::copy(&mut decoder, &mut output)? > 0, "Empty export");
    output.flush()?;
    Ok(())
}

pub fn save(dest: &Path, ext: &str, rows: Vec<Value>) -> Result<()> {
    ensure!(
        dest.is_absolute() && (1..=4096).contains(&rows.len()),
        "Invalid export"
    );
    if rows.len() == 1 {
        ensure!(
            dest.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(ext)),
            "Use a .{ext} filename."
        );
        match fs::symlink_metadata(dest) {
            Ok(meta) => ensure!(
                meta.is_file() && !meta.permissions().readonly(),
                "Choose a writable file."
            ),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        return preview_root::replace_file(dest, |file| {
            write_page(file, rows.into_iter().next().unwrap(), ext)
        });
    }
    let parent = dest.parent().context("Missing export directory")?;
    ensure!(
        !dest.try_exists()?,
        "The export folder already exists. / 書き出し先のフォルダーが既にあります。"
    );
    let stage = tempfile::Builder::new()
        .prefix(".vez-export-")
        .tempdir_in(parent)?;
    for (i, row) in rows.into_iter().enumerate() {
        let mut file = fs::File::create_new(stage.path().join(format!("{:04}.{ext}", i + 1)))?;
        write_page(&mut file, row, ext)?;
    }
    ensure!(!dest.try_exists()?, "The export folder already exists.");
    fs::rename(stage.path(), dest)?;
    // Nothing remains at the staging path. Do not attempt to delete a reused path.
    let _ = stage.keep();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use serde_json::json;
    fn row(bytes: &[u8]) -> Value {
        json!({"data": STANDARD.encode(bytes)})
    }

    #[test]
    fn failed_export_preserves_previous_file() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dest = tmp.path().join("原稿.PDF");
        fs::write(&dest, "prior")?;
        for bad in [
            json!({"path":"stale.pdf"}),
            row(b"not pdf"),
            json!({"data":"JVBERi0xLjQK!"}),
            row(b""),
        ] {
            assert!(save(&dest, "pdf", vec![bad]).is_err());
            assert_eq!(fs::read(&dest)?, b"prior");
        }
        assert!(save(&dest, "png", vec![row(b"bad")]).is_err());
        save(&dest, "pdf", vec![row(b"%PDF-1.7\n")])?;
        assert_eq!(fs::read(&dest)?, b"%PDF-1.7\n");
        assert_eq!(fs::read_dir(tmp.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn multipage_is_all_or_nothing() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("図-svg");
        assert!(save(&dir, "svg", vec![row(b"<svg/>"), json!({"data":"!"})]).is_err());
        assert_eq!(fs::read_dir(tmp.path())?.count(), 0);
        save(&dir, "svg", vec![row(b"<svg/>"), row(b"<svg id='2'/>")])?;
        assert!(save(&dir, "svg", vec![row(b"x"), row(b"y")]).is_err());
        assert_eq!(fs::read(dir.join("0002.svg"))?, b"<svg id='2'/>");
        assert!(extension("tinymist.exportScript").is_err());
        Ok(())
    }

    #[test]
    fn decodes_large_chunks_without_a_second_document_buffer() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("notes.txt");
        let bytes = "段落\n".repeat(65537);
        save(&file, "txt", vec![row(bytes.as_bytes())])?;
        assert_eq!(fs::read_to_string(&file)?, bytes);
        Ok(())
    }
}
