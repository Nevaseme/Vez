// SPDX-License-Identifier: GPL-3.0-or-later
//! Only selected data goes to a calculation. Structure editing on Windows
//! additionally needs the enclosing call on the same line (Molecule.At).
use super::{research_inputs, tool_catalog};
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use std::ops::Range;

pub struct Selection {
    pub sent: Range<usize>,
    original: Range<usize>,
    pub whole: bool,
    pub newline: bool,
}

fn side(chars: impl Iterator<Item = char>, chemistry: bool) -> (usize, bool) {
    let mut bytes = 0;
    let mut blank = true;
    for (i, ch) in chars.take_while(|c| *c != '\n').enumerate() {
        blank &= ch.is_whitespace();
        if chemistry && i < 8192 {
            bytes += ch.len_utf8();
        } else if !blank {
            break;
        }
    }
    (bytes, blank)
}

impl Selection {
    pub fn capture(
        original: Range<usize>,
        before: impl Iterator<Item = char>,
        after: impl Iterator<Item = char>,
        newline: bool,
        chemistry: bool,
    ) -> Self {
        let (left, at_start) = side(before, chemistry);
        let (right, at_end) = side(after, chemistry);
        Self {
            sent: original.start - left..original.end + right,
            original,
            whole: at_start && (newline || at_end),
            newline,
        }
    }

    pub fn local(&self) -> Range<usize> {
        self.original.start - self.sent.start..self.original.end - self.sent.start
    }

    // Restore the saved operation before selecting an editor. A saved
    // RDKit block can be opened through the ordinary research command too.
    pub fn request(
        &self,
        text: String,
        feature: Option<&'static str>,
        windows: bool,
        request: &mut Value,
    ) -> Result<&'static str> {
        let local = self.local();
        let selected = text.get(local.clone()).context("Invalid selection")?;
        let inputs = if self.whole {
            research_inputs::read(selected)?
        } else {
            None
        };
        let feature = if let Some(inputs) = inputs {
            let saved = inputs["mode"]
                .as_str()
                .and_then(tool_catalog::feature_for_operation)
                .context("Unknown research operation. / 未対応の研究操作です。")?;
            request["inputs"] = inputs;
            saved
        } else {
            feature.context(
                "Select one complete research block. / 研究ブロック全体を選択してください。",
            )?
        };
        let (start, end) = if windows {
            let start = text[..local.start].encode_utf16().count();
            (start, start + selected.encode_utf16().count())
        } else {
            (local.start, local.end)
        };
        request["start"] = json!(start);
        request["end"] = json!(end);
        request["feature"] = json!(feature);
        request["keepInputs"] = json!(self.whole);
        request["text"] = Value::String(text);
        Ok(if matches!(feature, "chemistry" | "rdkit") {
            "chemistry"
        } else {
            "research"
        })
    }

    // Replies from both backends are byte offsets even when the request used UTF-16.
    pub fn edit(&self, range: Range<usize>, block: bool) -> Result<Range<usize>> {
        ensure!(
            range.start <= range.end && range.end <= self.sent.len(),
            "Invalid research edit"
        );
        if block {
            ensure!(self.whole && range == self.local(), "Select whole lines");
        }
        Ok(self.sent.start + range.start..self.sent.start + range.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn take(s: &str, r: Range<usize>, chem: bool) -> Selection {
        Selection::capture(
            r.clone(),
            s[..r.start].chars().rev(),
            s[r.end..].chars(),
            s[r].ends_with('\n'),
            chem,
        )
    }

    #[test]
    fn saved_operation_wins_and_offsets_match_the_selected_backend() -> Result<()> {
        for (input, feature, backend) in [
            (
                json!({"mode":"rdkit","data":"CCO","option":"mono"}),
                "rdkit",
                "chemistry",
            ),
            (
                json!({"mode":"linear","data":"0,1\n2,3"}),
                "regression",
                "research",
            ),
        ] {
            let block = research_inputs::wrap(&input, "結果 🧪", true)?;
            assert!(research_inputs::starts_block(block.chars()));
            let region = take(&block, 0..block.len(), false);
            for windows in [false, true] {
                let mut request = json!({});
                assert_eq!(
                    region.request(block.clone(), None, windows, &mut request)?,
                    backend
                );
                assert_eq!(request["feature"], feature);
                assert_eq!(request["inputs"], input);
                let end = if windows {
                    block.encode_utf16().count()
                } else {
                    block.len()
                };
                assert_eq!(request["end"], end);
                assert_eq!(region.edit(0..block.len(), true)?, 0..block.len());
            }
        }
        assert!(!research_inputs::starts_block("x,y\n1,2".chars()));
        Ok(())
    }

    #[test]
    fn calculation_payload_is_independent_of_manuscript_size() {
        let prefix = "日本語🧪\n".repeat(100_000);
        let text = format!("{prefix}  x^2\nnext");
        let start = prefix.len() + 2;
        let sel = take(&text, start..start + 3, false);
        assert!(sel.whole);
        assert_eq!(&text[sel.sent.clone()], "x^2");
        assert_eq!(sel.edit(0..3, true).unwrap(), start..start + 3);
        assert!(sel.edit(1..3, true).is_err());
        assert!(sel.edit(0..4, false).is_err());
        assert_eq!(sel.edit(2..3, false).unwrap(), start + 2..start + 3);
        assert!(!take("abc\ndef", 0..1, false).whole);
        assert!(!take("abc\ndef", 1..3, false).whole);
        assert!(take("abc\ndef", 0..4, false).whole);
        assert!(take("abc\ndef", 4..7, false).whole);
    }

    #[test]
    fn chemistry_edits_translate_back_without_adjacent_lines() {
        let source = "章🧪\n前 #smiles(\"CCO\") 後\n次";
        let at = source.find("CCO").unwrap();
        let s = take(source, at..at, true);
        let line = &source[s.sent.clone()];
        assert_eq!(line, "前 #smiles(\"CCO\") 後");
        assert_eq!(
            &source[s
                .edit(line.find('#').unwrap()..line.find(')').unwrap() + 1, false)
                .unwrap()],
            "#smiles(\"CCO\")"
        );
        assert!(!s.whole);
        assert!(s.edit(s.local(), true).is_err());
        let huge = "🧪".repeat(100_000);
        let c = take(&huge, 100_000..100_000, true);
        assert!(c.sent.len() <= 65536);
        assert!(huge.get(c.sent).is_some());
    }
}
