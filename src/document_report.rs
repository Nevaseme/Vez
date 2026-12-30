// SPDX-License-Identifier: GPL-3.0-or-later
//! Turn existing Tinymist results into selectable text, without a second
//! request for the same document or a round trip through the desktop helper.
use anyhow::Result;
use base64::Engine as _;
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use unicode_segmentation::UnicodeSegmentation;

fn counts(text: &str, ja: bool) -> String {
    let chars = text.graphemes(true).count();
    let words = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .count();
    if ja {
        format!("{chars} 文字、約 {words} 語")
    } else {
        format!(
            "{chars} character{} · about {words} word{}",
            if chars == 1 { "" } else { "s" },
            if words == 1 { "" } else { "s" }
        )
    }
}

fn filename(value: &Value) -> &str {
    value
        .as_str()
        .unwrap_or_default()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
}

// Both callers use whole milliseconds. A zero may mean two callbacks ran
// within the same clock tick, even when the compiler did substantial work.
pub(super) fn milliseconds(ms: u128, ja: bool) -> String {
    match (ms, ja) {
        (0, true) => "1 ms 未満".into(),
        (0, false) => "<1 ms".into(),
        _ => format!("{ms} ms"),
    }
}

pub fn summary(data: &Value) -> Result<String> {
    let ja = data["japanese"] == true;
    let tr = |en, jp| if ja { jp } else { en };
    let source = data["text"].as_str().unwrap_or_default();
    let file = filename(&data["file"]);
    let main = filename(&data["main"]);
    let mut report = format!(
        "{}   {}\n",
        tr("Typeset document", "組版後の文書全体"),
        if main.is_empty() { file } else { main }
    );
    if let Some(pages) = data["page"].as_u64().filter(|n| *n > 0) {
        writeln!(
            report,
            "{pages} {}",
            tr(if pages == 1 { "page" } else { "pages" }, "ページ")
        )?;
    }
    if let Some(ms) = data["elapsed"].as_u64() {
        writeln!(
            report,
            "{}   {}",
            tr(
                "Last compile notification interval (start to finish)",
                "直近の組版通知の間隔（開始から完了まで）"
            ),
            milliseconds(ms.into(), ja)
        )?;
    }
    if let Some(encoded) = data["encoded"].as_str() {
        let bytes = base64::engine::general_purpose::STANDARD.decode(encoded)?;
        let text = std::str::from_utf8(&bytes)?;
        writeln!(
            report,
            "{}   {}",
            tr("Document text", "文書全体"),
            counts(text, ja)
        )?;
        writeln!(
            report,
            "{}",
            tr(
                "Counts include spaces and line breaks in the typeset text.",
                "組版後のテキストを、空白と改行も含めて数えています。"
            )
        )?;
    }
    // The editor already knows the byte offsets. They belong to the source,
    // not the typeset text, and must be checked against that exact snapshot.
    if let (Some(from), Some(to)) = (data["start"].as_u64(), data["end"].as_u64())
        && from < to
        && let Some(selection) = source.get(from as usize..to as usize)
    {
        writeln!(
            report,
            "{}   {}",
            tr(
                "Selected source (including Typst markup)",
                "原稿の選択範囲（Typst の記法を含む）"
            ),
            counts(selection, ja)
        )?;
    }
    writeln!(
        report,
        "{}",
        tr(
            "Word counts are estimates. For languages without spaces between words, use the character count.",
            "語数は概算です。日本語の文章では文字数を目安にしてください。"
        )
    )?;
    if let (Some(errors), Some(warnings)) = (
        data["diagnostics"][0].as_u64(),
        data["diagnostics"][1].as_u64(),
    ) {
        writeln!(
            report,
            "\n{}   {file}",
            tr("Active file", "編集中のファイル")
        )?;
        if ja {
            writeln!(report, "エラー {errors} 件、警告 {warnings} 件")?;
        } else {
            writeln!(report, "Errors   {errors}     Warnings   {warnings}")?;
        }
    }
    writeln!(
        report,
        "\n{}",
        tr("Fonts used in the document", "使用フォント")
    )?;
    let mut any = false;
    for font in data["used"].as_array().into_iter().flatten() {
        let Some(name) = ["fullName", "family"]
            .iter()
            .find_map(|k| font[*k].as_str().filter(|s| !s.is_empty()))
        else {
            continue;
        };
        any = true;
        write!(report, "• {name}")?;
        if let Some(style) = font["style"]
            .as_str()
            .filter(|s| !s.is_empty() && *s != "normal")
        {
            write!(report, "  {style}")?;
        }
        for (key, label) in [
            ("weight", tr("weight", "太さ")),
            ("uses", tr("uses", "使用回数")),
        ] {
            let value = &font[key];
            if value.is_number() || value.as_str().is_some_and(|s| !s.is_empty()) {
                write!(report, "  ·  {label} ")?;
                if let Some(s) = value.as_str() {
                    report.push_str(s)
                } else {
                    write!(report, "{value}")?;
                }
            }
        }
        let path = filename(&font["firstOccurFile"]);
        if !path.is_empty() {
            write!(
                report,
                "  ·  {} {path}",
                tr("first used in", "最初に使った箇所")
            )?;
            if let Some(n) = font["firstOccurLine"].as_u64().filter(|n| *n > 0) {
                if ja {
                    write!(report, " の {n} 行目")?;
                } else {
                    write!(report, ", line {n}")?;
                }
            }
        }
        report.push('\n');
    }
    if !any {
        writeln!(
            report,
            "{}",
            tr(
                "No font information was available.",
                "フォントの情報を取得できませんでした。"
            )
        )?;
    }
    if data["checkFonts"] == true
        && let Some(families) = data["families"].as_array().filter(|a| !a.is_empty())
    {
        let names: HashSet<_> = families
            .iter()
            .filter_map(|f| f["name"].as_str().map(str::to_lowercase))
            .collect();
        let mut missing = BTreeMap::new();
        let specification = Regex::new(r#"\bfont\s*:\s*(?:\([^)]*\)|"[^"]+")"#)?;
        let quoted = Regex::new(r#""([^"]+)""#)?;
        for field in specification.find_iter(source) {
            for name in quoted.captures_iter(field.as_str()) {
                let key = name[1].to_lowercase();
                if !names.contains(&key) {
                    missing.entry(key).or_insert_with(|| name[1].to_owned());
                }
            }
        }
        if !missing.is_empty() {
            writeln!(
                report,
                "\n{}\n{}",
                tr(
                    "Fonts Tinymist couldn't find for the active file",
                    "編集中のファイルで指定したフォントのうち、見つからなかったもの"
                ),
                missing.into_values().collect::<Vec<_>>().join(", ")
            )?;
        }
    }
    Ok(report)
}

// Tinymist returns a small HTML table. Never load a browser or execute HTML.
pub fn server(data: &Value, ja: bool) -> Result<String> {
    let primary = &data["primary"];
    let root = primary["root"].as_str().unwrap_or_default();
    let paths = &primary["fontPaths"];
    let html = primary["stats"]["alloc"].as_str().unwrap_or_default();
    let trimmed = Regex::new("(?is)<style[^>]*>.*?</style>")?
        .replace_all(html, "")
        .replace("</tr>", "\n")
        .replace("</td>", "\t");
    let raw = Regex::new("<[^>]+>")?.replace_all(&trimmed, "");
    let body = raw
        .trim()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    Ok(if ja {
        format!("プロジェクト   {root}\nフォントの検索先   {paths}\n\n{body}")
    } else {
        format!("Project   {root}\nFont folders   {paths}\n\n{body}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn notification_interval_does_not_claim_a_zero_time_compile() {
        use super::super::server_activity::CompileInfo;
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let mut info = CompileInfo::default();
        info.record("compileSuccess", &Value::Null, start);
        let missing = summary(&json!({"elapsed":info.elapsed})).unwrap();
        assert!(!missing.contains("notification") && !missing.contains(" ms"));
        for (us, en, ja) in [
            (0, "<1 ms", "1 ms 未満"),
            (999, "<1 ms", "1 ms 未満"),
            (1000, "1 ms", "1 ms"),
            (2125, "2 ms", "2 ms"),
        ] {
            info.record("compiling", &Value::Null, start);
            info.record(
                "compileSuccess",
                &Value::Null,
                start + Duration::from_micros(us),
            );
            for (japanese, expected) in [(false, en), (true, ja)] {
                let text = summary(&json!({"elapsed":info.elapsed,"japanese":japanese})).unwrap();
                let line = text.lines().find(|s| s.contains(" ms")).unwrap();
                assert!(line.ends_with(expected), "{line}");
                assert!(line.contains(if japanese { "通知" } else { "notification" }));
            }
        }
    }

    #[test]
    fn counts_selection_in_source_bytes_and_graphemes() {
        let mut data = json!({"text":"日本🧪","start":0,"end":10,"encoded":"YWJj","file":"part.typ","main":"book.typ",
          "diagnostics":[1,0],"elapsed":17,"page":4,"used":[{"family":"Example","firstOccurLine":6,"firstOccurFile":"part.typ","weight":400,"uses":null}]});
        let s = summary(&data).unwrap();
        assert!(
            s.contains("Selected source (including Typst markup)   3 characters")
                && s.contains("Document text   3 characters")
        );
        data["japanese"] = json!(true);
        let s = summary(&data).unwrap();
        for field in [
            "book.typ",
            "4 ページ",
            "エラー 1 件",
            "17 ms",
            "太さ 400",
            "part.typ の 6 行目",
        ] {
            assert!(s.contains(field), "{field}");
        }
        assert!(!s.contains("使用回数"));
        assert_eq!(counts("e\u{301}", false), "1 character · about 1 word");
    }
    #[test]
    fn optional_font_check_and_bounded_selection() {
        let mut d = json!({"file":"part.typ","start":0,"end":1,"text":"あ #set text(font: (\"ABC\", \"Other\"))","families":[{"name":"abc"}],"checkFonts":true});
        let r = summary(&d).unwrap();
        assert!(r.contains("Other") && !r.contains("ABC") && !r.contains("Selected source"));
        d["checkFonts"] = json!(false);
        assert!(!summary(&d).unwrap().contains("Other"));
        assert!(server(&json!({"primary":{"stats":{"alloc":"<style>b</style><tr><td>table &amp; cell</td></tr>"}}}),false).unwrap().ends_with("table & cell"));
    }
}
