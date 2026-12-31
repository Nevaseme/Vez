// SPDX-License-Identifier: GPL-3.0-or-later
//! Only the dictionary backend is platform specific. Do not pass the original
//! document, punctuation, or other commands to the OS dictionary.
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use std::time::Duration;

pub const LANGUAGES: [&str; 6] = ["en_US", "en_GB", "fr_FR", "de_DE", "es_ES", "it_IT"];
const MAX_SUGGESTIONS: usize = 200;

#[derive(Debug)]
struct Word {
    start: usize,
    text: String,
}

impl Word {
    fn offer(&self, replacement: &str, out: &mut Vec<Value>) {
        if out.len() < MAX_SUGGESTIONS
            && !replacement.is_empty()
            && replacement.len() < 512
            && replacement != self.text
            && !replacement.chars().any(char::is_control)
        {
            out.push(
                json!({"label":format!("{} → {}",self.text,replacement),"text":replacement,
                "start":self.start,"end":self.start+self.text.len()}),
            );
        }
    }
}

fn words(text: &str, base: usize) -> Result<Vec<Word>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut length = 0;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), '\0')))
    {
        if c.is_alphabetic() {
            if length == 0 {
                start = i;
            }
            length += 1;
        } else {
            if (2..=64).contains(&length) {
                ensure!(out.len() < 8192, "Select up to 8192 words.");
                out.push(Word {
                    start: base + start,
                    text: text[start..i].to_owned(),
                });
            }
            length = 0;
        }
    }
    Ok(out)
}

pub async fn check(text: &str, base: usize, language: &str) -> Result<Value> {
    ensure!(LANGUAGES.contains(&language), "Unknown dictionary.");
    let words = words(text, base)?;
    if words.is_empty() {
        return Ok(json!([]));
    }
    smol::future::or(
        async { Ok(Value::Array(dictionary(words, language).await?)) },
        async {
            smol::Timer::after(Duration::from_secs(12)).await;
            anyhow::bail!("Spell checking timed out.")
        },
    )
    .await
}

#[cfg(unix)]
async fn dictionary(words: Vec<Word>, language: &str) -> Result<Vec<Value>> {
    use super::compiler;
    use smol::io::AsyncWriteExt as _;
    use std::{path::Path, process::Stdio};
    let binary = [
        "/usr/bin/hunspell",
        "/opt/homebrew/bin/hunspell",
        "/usr/local/bin/hunspell",
    ]
    .into_iter()
    .map(Path::new)
    .find(|p| p.is_file())
    .context("Install Hunspell and the selected dictionary.")?;
    let mut cmd = compiler::command(binary);
    let mut proc = cmd
        .args(["-a", "-i", "UTF-8", "-d", language])
        .current_dir("/")
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stdin = proc.stdin.take().context("Missing spell checker input.")?;
    let stdout = proc
        .stdout
        .take()
        .context("Missing spell checker output.")?;
    let input = words
        .iter()
        .map(|word| format!("^{}\n", word.text))
        .collect::<String>();
    let (_, data) = smol::future::try_zip(
        async move {
            stdin.write_all(input.as_bytes()).await?;
            drop(stdin);
            anyhow::Ok(())
        },
        compiler::read_limited(stdout, 4 << 20),
    )
    .await?;
    ensure!(
        proc.status().await?.success(),
        "Check the installed Hunspell dictionaries."
    );
    Ok(hunspell_rows(&words, std::str::from_utf8(&data)?))
}

#[cfg(any(unix, test))]
fn hunspell_rows(words: &[Word], reply: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for (word, line) in words
        .iter()
        .zip(reply.lines().skip(1).filter(|s| !s.trim().is_empty()))
    {
        if let Some((prefix, replacements)) =
            line.strip_prefix("& ").and_then(|s| s.split_once(": "))
            && prefix.split_whitespace().next() == Some(&word.text)
        {
            for value in replacements.split(", ").take(4) {
                word.offer(value, &mut out);
            }
        }
        if out.len() >= MAX_SUGGESTIONS {
            break;
        }
    }
    out
}

#[cfg(windows)]
async fn dictionary(words: Vec<Word>, language: &str) -> Result<Vec<Value>> {
    let lang = language.replace('_', "-");
    let (tx, rx) = smol::channel::bounded(1);
    std::thread::Builder::new()
        .name("Vez spelling".into())
        .spawn(move || {
            let _ = tx.try_send(windows_rows(&words, &lang));
        })?;
    rx.recv().await?
}

#[cfg(windows)]
fn windows_rows(words: &[Word], lang: &str) -> Result<Vec<Value>> {
    use windows::{
        Win32::{
            Globalization::{ISpellCheckerFactory, SpellCheckerFactory},
            System::Com::*,
        },
        core::{HSTRING, PCWSTR, PWSTR},
    };
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: The guard never leaves the successfully initialized thread.
            unsafe { CoUninitialize() }
        }
    }
    // SAFETY: This dedicated thread owns all COM objects. Each input remains
    // alive and NUL terminated through the call. All returned strings are
    // copied and freed once with the COM allocator, including invalid UTF-16.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _init = Apartment;
        let factory: ISpellCheckerFactory =
            CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER)?;
        let checker = factory
            .CreateSpellChecker(&HSTRING::from(lang))
            .context("Install the selected spelling dictionary in Windows.")?;
        let mut out = Vec::new();
        for batch in words.chunks(96) {
            let mut text = Vec::<u16>::new();
            let mut starts = Vec::with_capacity(batch.len());
            for word in batch {
                starts.push(text.len());
                text.extend(word.text.encode_utf16());
                text.push(10);
            }
            text.push(0);
            let errors = checker.Check(PCWSTR(text.as_ptr()))?;
            for _ in 0..batch.len() {
                let mut err = None;
                errors.Next(&mut err).ok()?;
                let Some(err) = err else { break };
                let at = err.StartIndex()? as usize;
                let Ok(i) = starts.binary_search(&at) else {
                    continue;
                };
                let word = &batch[i];
                if err.Length()? as usize != word.text.encode_utf16().count() {
                    continue;
                }
                let choices = checker.Suggest(&HSTRING::from(&word.text))?;
                for _ in 0..4 {
                    let mut entry = [PWSTR::null()];
                    choices.Next(&mut entry, None).ok()?;
                    if entry[0].is_null() {
                        break;
                    }
                    let value = entry[0].to_string();
                    CoTaskMemFree(Some(entry[0].0.cast()));
                    word.offer(&value?, &mut out);
                }
                if out.len() >= MAX_SUGGESTIONS {
                    return Ok(out);
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_utf8_offsets_are_preserved_and_mismatched_words_ignored() -> Result<()> {
        let words = words("😀abcd *go @wrld", 5)?;
        let rows = hunspell_rows(
            &words,
            "@(#)\n& another 1 0: ignored\n\n*\n\n& wrld 2 0: world, wild\n",
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            json!({"label":"wrld → world","text":"world","start":19,"end":23})
        );
        Ok(())
    }
    #[test]
    fn dictionaries_receive_only_bounded_words() {
        assert!(words(&"abc ".repeat(8193), 0).is_err());
        assert!(words(&"a".repeat(65), 0).unwrap().is_empty());
        assert!(smol::block_on(check("text", 0, "../../dict")).is_err());
    }
    #[cfg(windows)]
    #[test]
    fn windows_spell_check_when_english_dictionary_is_installed() -> Result<()> {
        match smol::block_on(check("😀 wrld", 5, "en_US")) {
            Ok(rows) => {
                for row in rows.as_array().unwrap() {
                    assert_eq!(row["start"], 10);
                    assert_eq!(row["end"], 14);
                }
            }
            Err(error) if error.to_string().starts_with("Install the selected") => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }
}
