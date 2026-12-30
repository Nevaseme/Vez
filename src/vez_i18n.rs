// SPDX-License-Identifier: GPL-3.0-or-later
//! Opt-in translations for editor controls. Only call at presentation sites,
//! never on document text, user labels, action IDs or settings keys.
use std::sync::atomic::{AtomicU8, Ordering};

#[path = "locale_ja.rs"]
mod locale_ja;
pub use locale_ja::japanese;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Locale {
    English,
    Japanese,
}

static LOCALE: AtomicU8 = AtomicU8::new(Locale::English as u8);

pub fn set_locale(locale: Locale) {
    LOCALE.store(locale as u8, Ordering::Relaxed);
}

pub fn locale() -> Locale {
    match LOCALE.load(Ordering::Relaxed) {
        n if n == Locale::Japanese as u8 => Locale::Japanese,
        _ => Locale::English,
    }
}

// Compatibility for legacy menus, worker protocols and settings.
pub fn enabled() -> bool {
    locale() == Locale::Japanese
}

pub fn text(en: &'static str, ja: &'static str) -> &'static str {
    match locale() {
        Locale::Japanese => ja,
        Locale::English => en,
    }
}

#[derive(Clone, Copy)]
pub enum Message {
    FigureOutside,
    FigureOverlap,
    TextOverlap,
    MathBudget,
    ShorterRange,
    PdfUpdating,
    RestoreDraft,
    ProfileInstructions,
    ExportFormat,
    FindHeading,
    OpenMain,
    Saving,
    CheckingSource,
    PdfSavedOnly,
    WindowsPdf,
}

impl Message {
    pub fn text(self) -> &'static str {
        self.in_locale(locale())
    }

    fn in_locale(self, locale: Locale) -> &'static str {
        match locale {
            Locale::Japanese => locale_ja::message(self),
            Locale::English => match self {
                Self::FigureOutside => "Outside page",
                Self::FigureOverlap => "Possible figure overlap",
                Self::TextOverlap => "Possible text overlap",
                Self::MathBudget => {
                    "Some equations are shown as text because the preview reached its rendering limit."
                }
                Self::ShorterRange => "Select a shorter range or refresh the PDF.",
                Self::PdfUpdating => "Saved. Updating the PDF…",
                Self::RestoreDraft => "Restore to editor",
                Self::ProfileInstructions => {
                    "Edit the document, then stop recording to see request counts and response times."
                }
                Self::ExportFormat => "Choose an export format",
                Self::FindHeading => "Find a heading in the saved document",
                Self::OpenMain => "Open the main document in Live preview first.",
                Self::Saving => "Saving…",
                Self::CheckingSource => "Checking source…",
                Self::PdfSavedOnly => {
                    "Edit PDF uses the saved manuscript. Save all chapters and refresh the PDF first."
                }
                Self::WindowsPdf => {
                    "Writing annotations to a PDF requires the Windows version. Highlights are still saved locally."
                }
            },
        }
    }
}

pub fn label<T: AsRef<str> + From<&'static str>>(original: T) -> T {
    translate(original, locale())
}

fn translate<T: AsRef<str> + From<&'static str>>(original: T, locale: Locale) -> T {
    let translated = match locale {
        Locale::Japanese => japanese(original.as_ref()),
        Locale::English => None,
    };
    translated.map(T::from).unwrap_or(original)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_ids_are_independent_of_the_english_caption() {
        assert_eq!(Message::Saving.in_locale(Locale::Japanese), "保存中…");
        assert_eq!(Message::Saving.in_locale(Locale::English), "Saving…");
    }

    #[test]
    fn opt_in_translates_commands_but_leaves_unknown_text_alone() {
        assert_eq!(translate("Open Settings", Locale::English), "Open Settings");
        for key in [
            "Edit in source",
            "Apply and save",
            "Find next",
            "Close",
            "Go to page",
        ] {
            assert_eq!(translate(key, Locale::English), key);
            assert_ne!(translate(key, Locale::Japanese), key);
        }
        assert_eq!(translate("Open Settings", Locale::Japanese), "設定を開く");
        assert_eq!(translate("Save PDF", Locale::Japanese), "PDFを保存");
        assert_eq!(
            translate("New document.typ", Locale::Japanese),
            "New document.typ"
        );
    }
}

// Editor, project panel and settings live in separate crates. File I/O is
// confined to initialization and explicit changes in Settings.
pub const SWITCHES: &[(&str, &str, &str, &str, &str, bool)] = &[
    (
        "Preview",
        "プレビュー",
        "auto-root",
        "Detect the main document",
        "親原稿を自動判定",
        true,
    ),
    (
        "Status bar",
        "ステータスバー",
        "status",
        "Show Typst status",
        "Typst の情報を表示",
        true,
    ),
    (
        "Status bar",
        "ステータスバー",
        "compile-state",
        "Compilation status",
        "組版状態",
        true,
    ),
    (
        "Status bar",
        "ステータスバー",
        "characters",
        "Characters",
        "文字数",
        false,
    ),
    (
        "Status bar",
        "ステータスバー",
        "words",
        "Words",
        "単語数",
        false,
    ),
    (
        "Status bar",
        "ステータスバー",
        "pages",
        "Pages",
        "ページ数",
        false,
    ),
    (
        "Status bar",
        "ステータスバー",
        "source-name",
        "Document name",
        "原稿名",
        false,
    ),
    (
        "Writing panel",
        "執筆パネル",
        "panel",
        "Show writing panel",
        "執筆パネルを使う",
        true,
    ),
    (
        "Writing panel",
        "執筆パネル",
        "headings",
        "Headings",
        "見出し",
        true,
    ),
    (
        "Writing panel",
        "執筆パネル",
        "labels",
        "Figures, tables and equations",
        "図表と数式",
        true,
    ),
    (
        "Writing panel",
        "執筆パネル",
        "citations",
        "Citations",
        "文献",
        true,
    ),
    (
        "Writing panel",
        "執筆パネル",
        "symbols",
        "Symbols",
        "記号",
        true,
    ),
    (
        "Fonts",
        "フォント",
        "missing-fonts",
        "Check requested fonts in document summary",
        "原稿の統計で不足フォントを確認",
        true,
    ),
    (
        "Typing",
        "入力",
        "template",
        "Insert a template",
        "テンプレートを挿入",
        true,
    ),
    (
        "Typing",
        "入力",
        "paste-project",
        "Save pasted images relative to project root",
        "貼り付け先をプロジェクト基準にする",
        false,
    ),
    (
        "Typing",
        "入力",
        "drag-contents",
        "Show figure contents while dragging",
        "ドラッグ中に図表の中身も表示",
        false,
    ),
    (
        "Typing",
        "入力",
        "paste-tables",
        "Paste spreadsheet cells as Typst tables",
        "表計算のセルを Typst の表として貼り付け",
        true,
    ),
    (
        "Typing",
        "入力",
        "paste",
        "Paste images",
        "画像の貼り付け",
        true,
    ),
    (
        "Typing",
        "入力",
        "drop",
        "Insert dropped files",
        "ファイルのドロップで挿入",
        true,
    ),
    (
        "Typing",
        "入力",
        "comments",
        "Continue line comments",
        "行コメントを継続",
        true,
    ),
    (
        "Typing",
        "入力",
        "lists",
        "Continue lists",
        "箇条書きを継続",
        true,
    ),
    (
        "Research tools",
        "研究ツール",
        "plots",
        "Scientific plots",
        "学術グラフ",
        false,
    ),
    (
        "Research tools",
        "研究ツール",
        "regression",
        "Regression and curve fitting",
        "回帰分析・曲線近似",
        false,
    ),
    (
        "Research tools",
        "研究ツール",
        "algebra",
        "Symbolic math (SymPy)",
        "数式計算 (SymPy)",
        false,
    ),
    (
        "Research tools",
        "研究ツール",
        "diagrams",
        "Mermaid and Graphviz",
        "Mermaid・Graphviz",
        false,
    ),
    (
        "Research tools",
        "研究ツール",
        "crystals",
        "Crystal structures and powder XRD",
        "結晶構造図・粉末 XRD",
        false,
    ),
    (
        "Research tools",
        "研究ツール",
        "spectra",
        "Spectra",
        "スペクトル",
        false,
    ),
    (
        "Research tools",
        "研究ツール",
        "rdkit",
        "Advanced chemistry (RDKit)",
        "高度な化学機能 (RDKit)",
        false,
    ),
    (
        "Research tools",
        "研究ツール",
        "chemistry",
        "SMILES snippets and automatic imports",
        "SMILES の入力補完と自動インポート",
        true,
    ),
    (
        "Export",
        "書き出し",
        "context-export",
        "Export saved files from the project panel",
        "ファイル一覧から保存済みの原稿を書き出す",
        true,
    ),
    (
        "Document checks",
        "原稿のチェック",
        "unused",
        "Unused labels",
        "未参照のラベル",
        true,
    ),
    (
        "Document checks",
        "原稿のチェック",
        "uncited",
        "Uncited works",
        "未引用の文献",
        true,
    ),
    (
        "Document checks",
        "原稿のチェック",
        "broken",
        "Broken references",
        "参照切れ",
        true,
    ),
    (
        "Document checks",
        "原稿のチェック",
        "todos",
        "Unfinished work",
        "TODO と書きかけの箇所",
        true,
    ),
    (
        "Document checks",
        "原稿のチェック",
        "units",
        "Inconsistent unit spacing",
        "数値と単位の間隔の不統一",
        true,
    ),
    (
        "Document checks",
        "原稿のチェック",
        "layout",
        "PDF layout",
        "PDF のレイアウト",
        true,
    ),
    (
        "Document checks",
        "原稿のチェック",
        "profile",
        "Compilation timing",
        "組版時間の分析",
        true,
    ),
];

static ENABLED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn load_options(dir: Option<&std::path::Path>, legacy_counts: bool) {
    set_options(|key, default| {
        dir.and_then(|d| std::fs::read(d.join(key)).ok())
            .and_then(|v| match v.as_slice() {
                b"on" => Some(true),
                b"off" => Some(false),
                _ => None,
            })
            .unwrap_or(default || legacy_counts && matches!(key, "characters" | "words" | "pages"))
    });
}

pub fn set_options(mut enabled: impl FnMut(&str, bool) -> bool) {
    let mut bits = 0;
    for (i, &(_, _, key, _, _, default)) in SWITCHES.iter().enumerate() {
        if enabled(key, default) {
            bits |= 1u64 << i;
        }
    }
    ENABLED.store(bits, Ordering::Relaxed);
}

pub fn option(key: &str) -> bool {
    SWITCHES
        .iter()
        .position(|s| s.2 == key)
        .is_some_and(|i| ENABLED.load(Ordering::Relaxed) & (1u64 << i) != 0)
}

pub fn newline_prefix(line: &str, comments: bool, lists: bool) -> Option<&'static str> {
    let trimmed = line.trim_start();
    let markers: &[&str] = if comments && trimmed.starts_with("//") {
        &["/// ", "// "]
    } else if lists {
        &["- ", "+ "]
    } else {
        return None;
    };
    markers.iter().copied().find(|p| trimmed.starts_with(p))
}
#[test]
fn input_switches_and_legacy_counts() {
    assert_eq!(newline_prefix("  - 本文", true, true), Some("- "));
    assert_eq!(newline_prefix(" + item", true, false), None);
    assert_eq!(newline_prefix(" // hello", false, true), None);
    assert_eq!(newline_prefix("  /// ", true, true), Some("/// "));
    assert_eq!(newline_prefix("-32", true, true), None);
    let dir = std::env::temp_dir().join(format!("vez-flags-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    load_options(Some(&dir), false);
    assert!(option("paste") && option("drop") && !option("words"));
    for on in [false, true] {
        std::fs::write(dir.join("paste"), if on { "on" } else { "off" }).unwrap();
        load_options(Some(&dir), true);
        assert!(option("words") && option("drop"));
        assert_eq!(option("paste"), on);
    }
    std::fs::remove_file(dir.join("paste")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[path = "vez_folder.rs"]
mod folder;
pub use folder::valid_folder;
static IMAGE_FOLDER: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

pub fn set_image_folder(folder: String) {
    *IMAGE_FOLDER.write().unwrap() = if valid_folder(&folder) {
        folder
    } else {
        String::new()
    };
}

pub fn image_folder() -> String {
    IMAGE_FOLDER.read().unwrap().clone()
}
#[test]
fn folder_rules() {
    for x in ["", "assets", "図と写真/画像 2"] {
        assert!(valid_folder(x));
    }
    for x in [
        "..",
        "/temp",
        "a/../b",
        "a//b",
        r"C:\tmp",
        "bad\"file",
        "a/.",
        "$home",
    ] {
        assert!(!valid_folder(x));
    }
}
