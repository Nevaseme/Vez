// SPDX-License-Identifier: GPL-3.0-or-later
//! Compatible with the existing .vez-review.json files. Edits sent to the
//! editor use byte offsets. Only the historical file format uses UTF-16.
use super::preview_root;
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_BYTES: u64 = 2 << 20;
const CHANGED: &str = "Comments changed. Reopen the review.";
const MOVED: &str = "The original text changed or matches more than once.";

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn context(text: &str, at: usize, end: usize) -> String {
    fn side(chars: impl Iterator<Item = char>) -> usize {
        let (mut bytes, mut units) = (0, 0);
        for ch in chars {
            bytes += ch.len_utf8();
            units += ch.len_utf16();
            if units >= 24 {
                break;
            }
        }
        bytes
    }
    let left = side(text[..at].chars().rev());
    let right = side(text[end..].chars());
    digest(&text.as_bytes()[at - left..end + right])
}

fn find(text: &str, row: &Value) -> Option<usize> {
    let quote = row["quote"].as_str().filter(|s| !s.is_empty())?;
    if row["document"] == digest(text.as_bytes()) {
        let mut units = usize::try_from(row["at"].as_u64()?).ok()?;
        let mut start = 0;
        for ch in text.chars() {
            if units == 0 {
                break;
            }
            units = units.checked_sub(ch.len_utf16())?;
            start += ch.len_utf8();
        }
        return (units == 0 && text[start..].starts_with(quote)).then_some(start);
    }
    let at = text.find(quote)?;
    let next = at + quote.chars().next()?.len_utf8();
    (!text[next..].contains(quote) && row["context"] == context(text, at, at + quote.len()))
        .then_some(at)
}

fn read(root: &Path, path: &Path) -> Result<Vec<u8>> {
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    ensure!(
        preview_root::plain(root, path) && path.is_file(),
        "Invalid review file."
    );
    let mut data = Vec::new();
    File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= MAX_BYTES, "Review exceeds 2 MiB.");
    Ok(data)
}

pub fn inspect(input: &Value) -> Result<Value> {
    let file = Path::new(input["file"].as_str().context("No document")?);
    let root = Path::new(input["root"].as_str().context("No folder")?);
    ensure!(
        root.is_absolute() && preview_root::plain(root, file) && file.is_file(),
        "Choose a project file."
    );
    let mut sidecar = file.as_os_str().to_owned();
    sidecar.push(".vez-review.json");
    let path = PathBuf::from(sidecar);
    ensure!(!path.is_symlink(), "Linked review file.");
    let original = read(root, &path)?;
    let mut rows: Vec<Value> = if original.is_empty() && !path.try_exists()? {
        Vec::new()
    } else {
        serde_json::from_slice(original.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&original))?
    };
    ensure!(
        rows.len() <= 8192
            && rows.iter().all(|row| row["quote"].is_string()
                && (row["replacement"].is_null() || row["replacement"].is_string())),
        "Invalid review data."
    );
    let version = digest(&original);
    let Some(action) = input["action"].as_str() else {
        return Ok(json!({"rows":rows,"version":version}));
    };
    ensure!(input["version"] == version, CHANGED);
    let text = input["text"].as_str().context("Missing text.")?;
    let index = if action == "add" {
        let at = usize::try_from(input["start"].as_u64().context("Missing selection")?)?;
        let end = usize::try_from(input["end"].as_u64().context("Missing selection")?)?;
        let quote = text.get(at..end).context("Invalid selection")?;
        ensure!(
            !quote.is_empty() && quote.encode_utf16().count() <= 65535,
            "Select a short passage."
        );
        ensure!(rows.len() < 8192, "Too many comments.");
        rows.push(json!({"quote":quote,"at":text[..at].encode_utf16().count(),
            "document":digest(text.as_bytes()),"context":context(text,at,end)}));
        rows.len() - 1
    } else {
        usize::try_from(input["index"].as_u64().context("Choose a comment.")?)?
    };
    let row = rows.get_mut(index).context("Missing comment.")?;
    match action {
        "apply" => {
            let replacement = row["replacement"]
                .as_str()
                .context("Select a suggestion.")?;
            let at = find(text, row).context(MOVED)?;
            return Ok(
                json!({"start":at,"end":at+row["quote"].as_str().unwrap().len(),"text":replacement}),
            );
        }
        "remove" => {
            rows.remove(index);
        }
        "add" | "edit" => {
            let comment = input["comment"].as_str().unwrap_or("").trim();
            ensure!(
                !comment.is_empty() || input["replacement"].is_string(),
                "Write a comment or suggestion."
            );
            row["comment"] = json!(comment);
            row["author"] = json!(input["author"].as_str().unwrap_or("").trim());
            row["replacement"] = input["replacement"].clone();
        }
        _ => anyhow::bail!("Unknown review operation."),
    }
    let bytes = serde_json::to_vec(&rows)?;
    ensure!(bytes.len() as u64 <= MAX_BYTES, "Review exceeds 2 MiB.");
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("No folder")?)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    if original.is_empty() {
        temp.persist_noclobber(&path).context(CHANGED)?;
    } else {
        // Use a separate exclusive guard. Replacing a locked destination
        // can fail on Windows, and locking an old inode would race on Unix.
        let mut guard = path.as_os_str().to_owned();
        guard.push(".lock");
        let guard = PathBuf::from(guard);
        let lock = File::create_new(&guard).context(CHANGED)?;
        let _cleanup = tempfile::TempPath::try_from_path(&guard)?;
        drop(lock);
        ensure!(read(root, &path)? == original, CHANGED);
        temp.persist(&path).context(CHANGED)?;
    }
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_utf16_review_and_safe_edits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("sample.md");
        std::fs::write(&file, "🙌決定")?;
        let mut req = json!({"file":file,"root":dir.path(),"text":"🙌決定","start":4,"end":10,
            "author":"A","comment":"B","replacement":"C"});
        let initial = inspect(&req)?;
        req["version"] = initial["version"].clone();
        req["action"] = json!("add");
        inspect(&req)?;
        assert!(inspect(&req).is_err());
        req["action"] = Value::Null;
        let list = inspect(&req)?;
        assert_eq!(list["rows"][0]["at"], 2);
        req["version"] = list["version"].clone();
        req["action"] = json!("apply");
        req["index"] = json!(0);
        assert_eq!(inspect(&req)?, json!({"start":4,"end":10,"text":"C"}));
        req["text"] = json!("🙌決定決定");
        assert!(inspect(&req).is_err());
        req["action"] = json!("edit");
        req["comment"] = json!("changed");
        inspect(&req)?;
        req["action"] = json!("remove");
        assert!(inspect(&req).is_err());
        req["action"] = Value::Null;
        req["version"] = inspect(&req)?["version"].clone();
        req["action"] = json!("remove");
        inspect(&req)?;
        assert_eq!(
            std::fs::read_to_string(dir.path().join("sample.md.vez-review.json"))?,
            "[]"
        );
        Ok(())
    }

    #[test]
    fn review_context_survives_a_move_and_rejects_ambiguous_matches() {
        let side = "😀".repeat(14);
        let src = format!("{side}é{side}");
        let row = json!({"quote":"é","context":context(&src,side.len(),side.len()+2)});
        assert_eq!(find(&format!("test{src}"), &row), Some(4 + side.len()));
        assert_eq!(find(&format!("{src}{src}"), &row), None);
        assert_eq!(
            find("aa", &json!({"document":digest(b"aa"),"quote":"a","at":1})),
            Some(1)
        );
        assert_eq!(
            find(
                "😀a",
                &json!({"document":digest("😀a".as_bytes()),"quote":"a","at":1})
            ),
            None
        );
    }
}
