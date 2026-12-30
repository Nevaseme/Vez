// SPDX-License-Identifier: GPL-3.0-or-later
//! Opt-in translations for editor controls. Only call at presentation sites,
//! never on document text, user labels, action IDs or settings keys.
use std::sync::atomic::{AtomicBool, Ordering};

static JAPANESE: AtomicBool = AtomicBool::new(false);

pub fn set_enabled(enabled: bool) {
    JAPANESE.store(enabled, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    JAPANESE.load(Ordering::Relaxed)
}

pub fn label<T: AsRef<str> + From<&'static str>>(original: T) -> T {
    translate(original, enabled())
}

fn translate<T: AsRef<str> + From<&'static str>>(original: T, japanese: bool) -> T {
    if !japanese {
        return original;
    }
    match self::japanese(original.as_ref()) {
        Some(value) => T::from(value),
        None => original,
    }
}

pub fn japanese(text: &str) -> Option<&'static str> {
    Some(match text {
        "Profile language server" => "言語サーバーの通信を測定",
        "Open preview" => "プレビューを開く",
        "Show PDF" => "PDFを表示",
        "Export with Tinymist…" => "Tinymistで書き出す…",
        "Insert template…" => "テンプレートを挿入…",
        "Export saved file as PDF…" => "保存済みの原稿を PDF に書き出す…",
        "Document summary" => "原稿の統計",
        "Insert symbol…" => "記号を挿入…",
        "Insert label reference…" => "ラベルの参照を挿入…",
        "Font browser…" => "フォントを探す…",
        "Add font folder…" => "フォントフォルダーを追加…",
        "Template gallery…" => "テンプレートを探す…",
        "Packages" => "パッケージ",
        "Create local package…" => "ローカルパッケージを作成…",
        "Open local package…" => "ローカルパッケージを開く…",
        "Pin main file" => "メイン原稿に固定",
        "Unpin main file" => "メイン原稿の固定を解除",
        "View syntax tree" => "構文木を表示",
        "Copy ANSI highlight" => "ANSI色付きでコピー",
        "Debug Typst" => "Typstのデバッグ",
        "Profile document" => "組版時間を測定",
        "File coverage" => "ファイルのカバレッジ",
        "Test coverage" => "テストのカバレッジ",
        "Server statistics" => "サーバーの統計",
        "Language server logs" => "言語サーバーのログ",
        "Clear Tinymist cache" => "Tinymistのキャッシュを消去",
        "Restart Tinymist" => "Tinymistを再起動",
        "Open PDF in Tab…" => "PDFをタブで開く…",
        "Open PDF in Separate Window…" => "PDFを別ウィンドウで開く…",
        "Keep current document" => "現在の原稿に固定",
        "Preview active file" => "開いたファイルに切り替える",
        "Showing saved preview" => "保存時のプレビュー",
        "Compiled" => "組版完了",
        "Compiling…" => "組版中…",
        "Compile error" => "組版エラー",
        "Pages" => "ページ一覧",
        "Return to tab" => "タブに戻す",
        "Save annotated copy…" => "注釈付きで別名保存…",
        "Save notes to PDF…" => "元のPDFに注釈を保存…",
        "Annotations saved" => "注釈を保存しました",
        "Add a highlight first" => "先にハイライトを追加してください",
        "Highlight" => "ハイライト",
        "Select PDF text first" => "先にPDFの文字を選択してください",
        "Open in browser" => "ブラウザで開く",
        "Document view" => "文書表示",
        "Slide view" => "スライド表示",
        "File" => "ファイル",
        "Edit" => "編集",
        "Selection" => "選択",
        "View" => "表示",
        "Go" => "移動",
        "Run" => "実行",
        "Window" => "ウィンドウ",
        "Help" => "ヘルプ",
        "Zoom In" => "拡大",
        "Zoom Out" => "縮小",
        "Reset Zoom" => "ズームをリセット",
        "Reset All Zoom" => "すべてのズームをリセット",
        "Toggle Left Dock" => "左ドックの表示切り替え",
        "Toggle Right Dock" => "右ドックの表示切り替え",
        "Toggle Bottom Dock" => "下ドックの表示切り替え",
        "Toggle All Docks" => "すべてのドックの表示切り替え",
        "Editor Layout" => "エディタの分割",
        "Split Up" => "上に分割",
        "Split Down" => "下に分割",
        "Split Left" => "左に分割",
        "Split Right" => "右に分割",
        "Project Panel" => "プロジェクトパネル",
        "Outline Panel" => "アウトラインパネル",
        "Collab Panel" => "共同作業パネル",
        "Terminal Panel" => "ターミナルパネル",
        "Debugger Panel" => "デバッガーパネル",
        "Agent Panel" => "エージェントパネル",
        "Git Panel" => "Gitパネル",
        "Diagnostics" => "診断",
        "Toggle GPUI Inspector" => "GPUIインスペクターの切り替え",
        "About Vez" => "Vezについて",
        "Check for Updates" => "更新を確認",
        "Settings" => "設定",
        "Open Settings" => "設定を開く",
        "Open Settings File" => "設定ファイルを開く",
        "Open Project Settings" => "プロジェクト設定を開く",
        "Open Project Settings File" => "プロジェクトの設定ファイルを開く",
        "Open Default Settings" => "既定の設定を開く",
        "Open Keymap" => "キーマップを開く",
        "Open Keymap File" => "キーマップファイルを開く",
        "Open Default Key Bindings" => "既定のショートカットを開く",
        "Select Theme..." => "テーマを選択…",
        "Select Icon Theme..." => "アイコンテーマを選択…",
        "Extensions" => "拡張機能",
        "Install CLI" => "CLIをインストール",
        "Hide Vez" => "Vezを隠す",
        "Hide Others" => "ほかを隠す",
        "Show All" => "すべて表示",
        "Quit Vez" => "Vezを終了",
        "New" => "新規ファイル",
        "New File" => "新規ファイル",
        "New Folder" => "新規フォルダー",
        "New Window" => "新規ウィンドウ",
        "Open File..." => "ファイルを開く…",
        "Open Folder..." => "フォルダーを開く…",
        "Open…" => "開く…",
        "Open Recent…" => "最近使った項目を開く…",
        "Open Remote…" => "リモートで開く…",
        "Add Folder to Project…" => "プロジェクトにフォルダーを追加…",
        "Save" => "保存",
        "Save As…" => "名前を付けて保存…",
        "Save All" => "すべて保存",
        "Close Editor" => "エディタを閉じる",
        "Close Project" => "プロジェクトを閉じる",
        "Close Window" => "ウィンドウを閉じる",
        "Undo" => "元に戻す",
        "Redo" => "やり直す",
        "Cut" => "切り取り",
        "Copy" => "コピー",
        "Paste" => "貼り付け",
        "Delete" => "削除",
        "Select All" => "すべて選択",
        "Copy and Trim" => "空白を除いてコピー",
        "Find" => "検索",
        "Find in Project" => "プロジェクト内を検索",
        "Toggle Line Comment" => "行コメントの切り替え",
        "Expand Selection" => "選択範囲を広げる",
        "Shrink Selection" => "選択範囲を狭める",
        "Select Next Sibling" => "次の兄弟要素を選択",
        "Select Previous Sibling" => "前の兄弟要素を選択",
        "Add Cursor Above" => "上にカーソルを追加",
        "Add Cursor Below" => "下にカーソルを追加",
        "Select Next Occurrence" => "次の一致箇所を選択",
        "Select Previous Occurrence" => "前の一致箇所を選択",
        "Select All Occurrences" => "一致箇所をすべて選択",
        "Move Line Up" => "行を上へ移動",
        "Move Line Down" => "行を下へ移動",
        "Duplicate Selection" => "選択範囲を複製",
        "Back" => "戻る",
        "Forward" => "進む",
        "Command Palette..." => "コマンドパレット…",
        "Go to File..." => "ファイルに移動…",
        "Go to Symbol in Project" => "プロジェクト内のシンボルに移動",
        "Go to Symbol in Editor..." => "ファイル内のシンボルに移動…",
        "Go to Line/Column..." => "行・列に移動…",
        "Go to Definition" => "定義に移動",
        "Go to Declaration" => "宣言に移動",
        "Go to Type Definition" => "型定義に移動",
        "Find All References" => "すべての参照を検索",
        "Show Incoming Calls" => "呼び出し元を表示",
        "Show Outgoing Calls" => "呼び出し先を表示",
        "Next Problem" => "次の問題",
        "Previous Problem" => "前の問題",
        "Spawn Task" => "タスクを実行",
        "Start Debugger" => "デバッガーを起動",
        "Edit tasks.json…" => "tasks.jsonを編集…",
        "Edit debug.json…" => "debug.jsonを編集…",
        "Continue" => "続行",
        "Step Over" => "ステップオーバー",
        "Step Into" => "ステップイン",
        "Step Out" => "ステップアウト",
        "Toggle Breakpoint" => "ブレークポイントの切り替え",
        "Edit Breakpoint" => "ブレークポイントを編集",
        "Clear All Breakpoints" => "すべてのブレークポイントを削除",
        "Minimize" => "最小化",
        "Zoom" => "ズーム",
        "View Release Notes Locally" => "リリースノートを開く",
        "View Telemetry" => "テレメトリーを表示",
        "View Dependency Licenses" => "ライセンスを表示",
        "Show Welcome" => "ようこそ画面を開く",
        "File Bug Report..." => "不具合を報告…",
        "Request Feature..." => "機能をリクエスト…",
        "Email Zed..." => "Zedにメールを送る…",
        "Documentation" => "ドキュメント",
        "Zed Repository" => "Zedのリポジトリ",
        "Zed Twitter" => "Zedの公式アカウント",
        "Join the Team" => "採用情報",
        "General" => "全般",
        "General Settings" => "基本設定",
        "Security" => "セキュリティ",
        "Privacy" => "プライバシー",
        "Appearance" => "外観",
        "Theme" => "テーマ",
        "Theme Mode" => "テーマモード",
        "Theme Name" => "テーマ名",
        "Mode" => "モード",
        "Light Theme" => "ライトテーマ",
        "Dark Theme" => "ダークテーマ",
        "Icon Theme" => "アイコンテーマ",
        "Icon Theme Name" => "アイコンテーマ名",
        "Light Icon Theme" => "ライトアイコンテーマ",
        "Dark Icon Theme" => "ダークアイコンテーマ",
        "Buffer Font" => "エディタのフォント",
        "UI Font" => "UIフォント",
        "Font" => "フォント",
        "Font Family" => "フォントファミリー",
        "Font Size" => "フォントサイズ",
        "Font Weight" => "フォントの太さ",
        "Line Height" => "行の高さ",
        "Custom Line Height" => "行の高さの指定",
        "Font Features" => "フォント機能",
        "Font Fallbacks" => "代替フォント",
        "Agent Panel Font" => "エージェントパネルのフォント",
        "Markdown Preview Font" => "Markdownプレビューのフォント",
        "Text Rendering" => "テキストの描画",
        "Cursor" => "カーソル",
        "Cursor Blink" => "カーソルの点滅",
        "Cursor Animation" => "カーソルのアニメーション",
        "Cursor Shape" => "カーソルの形状",
        "Highlighting" => "強調表示",
        "Guides" => "ガイド",
        "Keybindings" => "キーボードショートカット",
        "Keymap" => "キーマップ",
        "Base Keymap" => "基本キーマップ",
        "Modal Editing" => "モード編集",
        "Auto Save" => "自動保存",
        "Auto Update" => "自動更新",
        "Scrolling" => "スクロール",
        "Signature Help" => "シグネチャヘルプ",
        "Hover Popover" => "ホバー時の表示",
        "Drag And Drop Selection" => "選択範囲のドラッグ＆ドロップ",
        "Gutter" => "行番号欄",
        "Scrollbar" => "スクロールバー",
        "Minimap" => "ミニマップ",
        "Toolbar" => "ツールバー",
        "Editor" => "エディタ",
        "File Types" => "ファイルの種類",
        "Inline Diagnostics" => "行内の診断",
        "Languages" => "言語",
        "Languages & Tools" => "言語とツール",
        "Search" => "検索",
        "Command Palette" => "コマンドパレット",
        "File Finder" => "ファイル検索",
        "File Scan" => "ファイルスキャン",
        "Search & Files" => "検索とファイル",
        "Status Bar" => "ステータスバー",
        "Title Bar" => "タイトルバー",
        "Tab Bar" => "タブバー",
        "Tab Settings" => "タブの設定",
        "Preview Tabs" => "プレビュータブ",
        "Layout" => "レイアウト",
        "Pane Split Direction" => "ペインの分割方向",
        "Window & Layout" => "ウィンドウとレイアウト",
        "Collaboration Panel" => "共同作業パネル",
        "Panels" => "パネル",
        "Debugger" => "デバッガー",
        "Environment" => "環境",
        "Display Settings" => "表示設定",
        "Behavior Settings" => "動作設定",
        "Layout Settings" => "レイアウト設定",
        "Advanced Settings" => "詳細設定",
        "Terminal" => "ターミナル",
        "Git Integration" => "Git連携",
        "Version Control" => "バージョン管理",
        "Calls" => "通話",
        "Collaboration" => "共同作業",
        "Agent Configuration" => "エージェントの設定",
        "Network" => "ネットワーク",
        "Indentation" => "インデント",
        "Wrapping" => "折り返し",
        "Indent Guides" => "インデントガイド",
        "Formatting" => "フォーマット",
        "Autoclose" => "自動で閉じる",
        "Whitespace" => "空白文字",
        "Completions" => "入力補完",
        "Inlay Hints" => "インレイヒント",
        "Tasks" => "タスク",
        "Miscellaneous" => "その他",
        "Edit Predictions" => "編集予測",
        "Workspace Restoration" => "ワークスペースの復元",
        "Settings Profiles" => "設定プロファイル",
        "Scoped Settings" => "適用範囲別の設定",
        "Restore On Startup" => "起動時に復元",
        "Restore Unsaved Buffers" => "未保存の内容を復元",
        "Trust All Projects By Default" => "すべてのプロジェクトを既定で信頼",
        "Accessible Mode" => "アクセシビリティモード",
        "On New Window" => "新しいウィンドウを開くとき",
        "On Last Window Closed" => "最後のウィンドウを閉じたとき",
        "When Closing With No Tabs" => "タブがない状態で閉じるとき",
        "Suggest Extensions" => "拡張機能を提案",
        "No Results" => "結果なし",
        "Reset to Default" => "既定値に戻す",
        "Search settings" => "設定を検索",
        "Search Settings" => "設定を検索",
        "Project" => "プロジェクト",
        "User" => "ユーザー",
        "Restricted Mode" => "制限モード",
        "Save PDF" => "PDFを保存",
        "Draft" => "下書き",
        "Edit PDF" => "PDFを編集",
        "Edit PDF (Preview)" => "PDFを編集（試験機能）",
        "Live" => "ライブ",
        "Low RAM" => "省メモリ",
        "Follow" => "追従",
        "Retry" => "再試行",
        "Reload" => "再読み込み",
        "Refresh" => "更新",
        "Go to page" => "ページに移動",
        "Find next" => "次を検索",
        "Edit in source" => "原稿で編集",
        "Apply and save" => "適用して保存",
        "Edit PDF is off. Copy any changes before closing." => {
            "Edit PDF はオフです。必要な変更をコピーしてから閉じてください。"
        }
        "Saving…" => "保存中…",
        "Tools" => "ツール",
        "Dock" => "ペインに戻す",
        "Open in separate window" => "別ウィンドウで開く",
        "Preview document…" => "プレビューする原稿を選択…",
        "Outline" => "アウトライン",
        "Figures, tables & equations" => "図・表・数式",
        "Check document" => "原稿をチェック",
        "Insert table" => "表を挿入",
        "Arrange figures and tables…" => "図表を配置…",
        "Edit table…" => "表を編集…",
        "Insert image" => "画像を挿入",
        "Citations…" => "引用…",
        "Writing tools…" => "執筆ツール…",
        "Zoom in" => "拡大",
        "Zoom out" => "縮小",
        "Go to page (Ctrl+G)" => "ページに移動（Ctrl+G）",
        "Find (Ctrl+F)" => "検索（Ctrl+F）",
        "Follow the source cursor" => "原稿のカーソルに追従",
        "Center on cursor" => "カーソル位置を中央に表示",
        "Pause following" => "追従を停止",
        "Return to cursor and resume following" => "カーソル位置に戻って追従を再開",
        "Show cursor once" => "現在のカーソル位置を表示",
        "Export including unsaved edits" => "未保存の編集を含めて書き出す",
        "Export saved source files" => "保存した原稿を書き出す",
        "Preview Typst to the Side (Ctrl+K V)" => "Typstを横にプレビュー（Ctrl+K V）",
        "Cancel" => "キャンセル",
        "Close" => "閉じる",
        "Copy Path" => "パスをコピー",
        "Copy Relative Path" => "相対パスをコピー",
        "Rename" => "名前を変更",
        "Duplicate" => "複製",
        "Reveal in File Explorer" => "エクスプローラーで表示",
        "Open in Terminal" => "ターミナルで開く",
        "Move to Trash" => "ごみ箱に移動",
        "Close Tab" => "タブを閉じる",
        "Close Other Tabs" => "他のタブを閉じる",
        "Close All Tabs" => "すべてのタブを閉じる",
        "Split Pane" => "ペインを分割",
        "New Terminal" => "新しいターミナル",
        "Replace" => "置換",
        "Replace All" => "すべて置換",
        "Search in Project" => "プロジェクト内を検索",
        "Match Case" => "大文字と小文字を区別",
        "Whole Word" => "単語単位",
        "Regular Expression" => "正規表現",
        "Next Match" => "次の一致",
        "Previous Match" => "前の一致",
        "Find Next" => "次を検索",
        "Find Previous" => "前を検索",
        "Open Recent" => "最近使った項目を開く",
        "Open Folder" => "フォルダーを開く",
        "Open File" => "ファイルを開く",
        "Open Project" => "プロジェクトを開く",
        "Toggle Left Panel" => "左パネルの表示切り替え",
        "Toggle Right Panel" => "右パネルの表示切り替え",
        "Toggle Bottom Panel" => "下パネルの表示切り替え",
        "Search settings…" => "設定を検索…",
        "Back (Alt+Left)" => "戻る（Alt+左）",
        "Forward (Alt+Right)" => "進む（Alt+右）",
        "Fit page" => "ページ全体を表示",
        "Fit width" => "幅に合わせる",
        "Close Others" => "ほかを閉じる",
        "Close All" => "すべて閉じる",
        "Close Left" => "左側を閉じる",
        "Close Right" => "右側を閉じる",
        "Close Saved" => "保存済みを閉じる",
        "Pin Tab" => "タブを固定",
        "Unpin Tab" => "タブの固定を解除",
        "Reveal in Project Panel" => "プロジェクトパネルで表示",
        "Open in Default App" => "既定のアプリで開く",
        "Reveal in Explorer" => "エクスプローラーで表示",
        "Open Terminal" => "ターミナルを開く",
        "Search Inside" => "フォルダー内を検索",
        "Copy File Name" => "ファイル名をコピー",
        "Collapse All" => "すべて折りたたむ",
        "Expand All" => "すべて展開",
        "Add Folders to Project…" => "プロジェクトにフォルダーを追加…",
        "Add to .git/info/exclude" => ".git/info/excludeに追加",
        "Add to .gitignore" => ".gitignoreに追加",
        "Compare Marked Files" => "選択したファイルを比較",
        "Copy File Permalink" => "ファイルの固定リンクをコピー",
        "Download..." => "ダウンロード…",
        "Find in Folder…" => "フォルダー内を検索…",
        "Fold Directory" => "フォルダーを折りたたむ",
        "Open File Permalink" => "ファイルの固定リンクを開く",
        "Open Markdown Preview" => "Markdownプレビューを開く",
        "Open SVG Preview" => "SVGプレビューを開く",
        "Quick Look" => "クイックルック",
        "Remove from Project" => "プロジェクトから削除",
        "Restore File" => "ファイルを復元",
        "Trash" => "ごみ箱に移動",
        "Unfold Directory" => "フォルダーを展開",
        "View History" => "履歴を表示",
        "Close Clean" => "保存済みのタブを閉じる",
        "Close Multibuffers" => "マルチバッファを閉じる",
        "New Center Terminal" => "中央にターミナルを開く",
        "New…" => "新規…",
        "Search Project" => "プロジェクトを検索",
        "Search Symbols" => "シンボルを検索",
        "Services" => "サービス",
        "Close Search Bar" => "検索バーを閉じる",
        "Collapse All Files" => "すべてのファイルを折りたたむ",
        "Expand All Files" => "すべてのファイルを展開",
        "Replace All Matches" => "すべて置換",
        "Replace Next Match" => "次の一致箇所を置換",
        "Replace with…" => "置換後の文字列…",
        "Search…" => "検索…",
        "Select All Matches" => "一致箇所をすべて選択",
        "Select Next Match" => "次の一致箇所を選択",
        "Select Previous Match" => "前の一致箇所を選択",
        "Toggle Replace" => "置換欄の表示切り替え",
        "Toggle Search Selection" => "選択範囲内の検索を切り替え",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_in_translates_commands_but_leaves_unknown_text_alone() {
        assert_eq!(translate("Open Settings", false), "Open Settings");
        for key in [
            "Edit in source",
            "Apply and save",
            "Find next",
            "Close",
            "Go to page",
        ] {
            assert_eq!(translate(key, false), key);
            assert_ne!(translate(key, true), key);
        }
        assert_eq!(translate("Open Settings", true), "設定を開く");
        assert_eq!(translate("Save PDF", true), "PDFを保存");
        assert_eq!(translate("New document.typ", true), "New document.typ");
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
