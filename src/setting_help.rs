// SPDX-License-Identifier: GPL-3.0-or-later
// Display JSON paths on hover without adding a line to every checkbox.
use super::*;
pub(super) fn writing_help(key: &str, title: &'static str, cx: &mut App) -> gpui::AnyView {
    let ((path, description), ja) = match key {
        "auto-root" => (
            settings::VezPreviewSettings::help("auto_root"),
            "章だけを開いたときも、その章を読み込む原稿を探して全体を表示します。",
        ),
        "status" => (
            settings::VezStatusSettings::help("enabled"),
            "原稿を開いたとき、画面下部に選んだ情報を表示します。",
        ),
        "compile-state" => (
            settings::VezStatusSettings::help("compile_state"),
            "組版中か、エラーがあるかをステータスバーに表示します。",
        ),
        "characters" => (
            settings::VezStatusSettings::help("characters"),
            "ステータスバーで文字数を確認できます。",
        ),
        "words" => (
            settings::VezStatusSettings::help("words"),
            "ステータスバーで単語数を確認できます。",
        ),
        "pages" => (
            settings::VezStatusSettings::help("pages"),
            "組版後のページ数をステータスバーに表示します。",
        ),
        "source-name" => (
            settings::VezStatusSettings::help("source_name"),
            "どのファイルを組版しているかをステータスバーに表示します。",
        ),
        "panel" => (
            settings::VezPanelSettings::help("enabled"),
            "プレビュー内で見出しや文献などを探すパネルを使えます。",
        ),
        "headings" => (
            settings::VezPanelSettings::help("headings"),
            "見出しの一覧から該当する節へ移動できます。",
        ),
        "labels" => (
            settings::VezPanelSettings::help("labels"),
            "ラベルの付いた図表や数式を一覧に表示します。",
        ),
        "citations" => (
            settings::VezPanelSettings::help("citations"),
            "文献を探して原稿に引用を挿入できます。",
        ),
        "symbols" => (
            settings::VezPanelSettings::help("symbols"),
            "記号を探して原稿に挿入できます。",
        ),
        "missing-fonts" => (
            settings::VezCheckSettings::help("missing_fonts"),
            "原稿の統計で、指定したフォントが見つからない場合に知らせます。",
        ),
        "template" => (
            settings::VezWritingSettings::help("template"),
            "新しい原稿を書くときにテンプレートを選べます。",
        ),
        "paste-project" => (
            settings::VezWritingSettings::help("paste_project"),
            "画像の保存先を、原稿のあるフォルダーからプロジェクトのルート基準に変えます。",
        ),
        "drag-contents" => (
            settings::VezWritingSettings::help("drag_contents"),
            "Live プレビューで図表を移動・拡縮するときに、枠の内側に図表の中身も表示します。",
        ),
        "paste-tables" => (
            settings::VezWritingSettings::help("paste_tables"),
            "空行に貼り付けた表計算のセル範囲を、編集できる Typst の表に変換します。",
        ),
        "paste" => (
            settings::VezWritingSettings::help("paste"),
            "貼り付けた画像を保存し、原稿に画像を表示するコードを挿入します。",
        ),
        "drop" => (
            settings::VezWritingSettings::help("drop_files"),
            "対応するファイルを原稿にドロップすると、表示に必要なコードを挿入します。",
        ),
        "comments" => (
            settings::VezWritingSettings::help("comments"),
            "行コメントの途中で Enter を押すと、次の行にも // を付けます。",
        ),
        "plots" => (
            settings::VezWritingSettings::help("plots"),
            "CSV・Excel・MATLAB の数値列からグラフを作ります。追加ファイルは執筆ツール → 研究ツールで管理します。",
        ),
        "regression" => (
            settings::VezWritingSettings::help("regression"),
            "多項式・指数・ガウス曲線を数値データに当てはめます。追加ファイルは執筆ツール → 研究ツールで管理します。",
        ),
        "algebra" => (
            settings::VezWritingSettings::help("algebra"),
            "式の微分・積分・方程式の求解・式変形を行います。追加ファイルは執筆ツール → 研究ツールで管理します。",
        ),
        "diagrams" => (
            settings::VezWritingSettings::help("diagrams"),
            "Mermaid と DOT の図をこの PC で作成します。追加ファイルは執筆ツール → 研究ツールで管理します。",
        ),
        "crystals" => (
            settings::VezWritingSettings::help("crystals"),
            "CIF から単位格子図と粉末回折ピークを作成します。追加ファイルは執筆ツール → 研究ツールで管理します。",
        ),
        "spectra" => (
            settings::VezWritingSettings::help("spectra"),
            "JCAMP-DX や 2 列のデータから IR・ラマン・NMR スペクトルを描きます。追加ファイルは執筆ツール → 研究ツールで管理します。",
        ),
        "rdkit" => (
            settings::VezWritingSettings::help("rdkit"),
            "RDKit で構造式や分子の物性を計算します。追加ファイルの取得・削除は執筆ツール → 化学構造式・反応図 → RDKit から行えます。",
        ),
        "chemistry" => (
            settings::VezWritingSettings::help("chemistry"),
            "信頼したTypst原稿で構造式の入力を補完し、必要な関数を自動でインポートします。",
        ),
        "lists" => (
            settings::VezWritingSettings::help("lists"),
            "箇条書きで Enter を押すと、次の項目を続けられます。",
        ),
        "context-export" => (
            settings::VezPdfSettings::help("context_export"),
            "ファイル一覧で原稿を右クリックし、保存済みの内容を書き出せます。",
        ),
        "unused" => (
            settings::VezCheckSettings::help("unused"),
            "本文から参照されていないラベルを探します。",
        ),
        "uncited" => (
            settings::VezCheckSettings::help("uncited"),
            "文献リストのうち、原稿で引用していない項目を探します。",
        ),
        "broken" => (
            settings::VezCheckSettings::help("broken"),
            "参照先が見つからない箇所を探します。",
        ),
        "todos" => (
            settings::VezCheckSettings::help("todos"),
            "原稿チェックで TODO などの書きかけの箇所を探します。",
        ),
        "units" => (
            settings::VezCheckSettings::help("units"),
            "数値と単位の間で空白の入れ方が混在していないか確認します。",
        ),
        "layout" => (
            settings::VezCheckSettings::help("layout"),
            "原稿チェックにPDFのレイアウト確認を含めます。",
        ),
        "profile" => (
            settings::VezWritingSettings::help("profile"),
            "組版に時間のかかる箇所を調べられます。",
        ),
        _ => return ui::Tooltip::with_meta("Vez", None, key.to_owned(), cx),
    };
    ui::Tooltip::with_meta(title, None, format!("{}\n{path}", tr(description, ja)), cx)
}

pub(super) fn language_help(
    key: &'static str,
    value: &'static str,
    title: &'static str,
    cx: &mut App,
) -> gpui::AnyView {
    let path = if key == "format_on_save" {
        "languages.Typst.format_on_save".to_owned()
    } else {
        format!("lsp.tinymist.settings.{key}")
    };
    let help = match (key, value) {
        ("formatterMode", "typstyle") => tr(
            "Format Typst source with Typstyle. Set the line width and indentation below.",
            "Typstyle で原稿を整形します。下の項目で行の長さと字下げを調整できます。",
        ),
        ("formatterMode", "typstfmt") => tr(
            "Use Typstfmt for formatting. Its spacing and line breaks may differ from Typstyle’s.",
            "Typstfmt で原稿を整形します。Typstyle とは空白や改行の入れ方が異なります。",
        ),
        ("formatterMode", "disable") => tr(
            "Turn off Tinymist’s formatter, including formatting on save.",
            "Tinymist による整形を停止します。保存時にも整形しません。",
        ),
        ("format_on_save", "on") => tr(
            "Run the configured formatter each time a Typst file is saved.",
            "Typst ファイルを保存するたびに、選んだ整形ツールで原稿を整えます。",
        ),
        ("format_on_save", "off") => tr(
            "Save your text as written. You can still format it manually.",
            "入力したまま保存します。必要なときは手動で整形できます。",
        ),
        ("formatterPrintWidth", _) => tr(
            "Target line length in the source. This does not change the width of the printed page.",
            "原稿を整形するときの1行の長さの目安です。印刷する紙面の幅は変わりません。",
        ),
        ("formatterIndentSize", _) => tr(
            "Number of spaces per indentation level when formatting the source.",
            "整形時に、字下げ1段につき使うスペースの数です。",
        ),
        ("formatterProseWrap", "none") => tr(
            "Keep the line breaks you put in paragraphs.",
            "段落内の改行をそのまま残します。",
        ),
        ("formatterProseWrap", "fill") => tr(
            "Reflow paragraphs to fit the chosen line width.",
            "指定した行の長さに合わせて段落内の改行を入れ直します。",
        ),
        ("formatterProseWrap", "sentence") => tr(
            "Start each sentence on a new line in the source.",
            "原稿を整形するときに文ごとに改行します。",
        ),
        ("lint.enabled", "true") => tr(
            "Flag potential problems even if the document compiles.",
            "組版に成功しても、見直したほうがよい箇所を知らせます。",
        ),
        ("lint.enabled", "false") => tr(
            "Skip lint checks. Typst still reports compilation errors.",
            "追加のチェックを省きます。組版エラーは引き続き表示します。",
        ),
        ("lint.when", "onSave") => tr(
            "If linting is on, check the file when you save.",
            "静的チェックがオンの場合、原稿の保存時に検査します。",
        ),
        ("lint.when", "onType") => tr(
            "If linting is on, check edits before you save.",
            "静的チェックがオンの場合、保存を待たずに入力中も検査します。",
        ),
        ("systemFonts", "true") => tr(
            "Use fonts installed on this computer as well as project fonts.",
            "プロジェクトのフォントに加え、この PC のフォントも組版に使います。",
        ),
        ("systemFonts", "false") => tr(
            "Ignore system fonts. Check the preview for substitutions.",
            "この PC のシステムフォントを使いません。書体が変わることがあります。",
        ),
        ("completion.symbol", "step") => tr(
            "Choose a base symbol first, then its variants.",
            "まず記号を選び、次にその記号の向きや種類を選びます。",
        ),
        ("completion.symbol", "stepless") => tr(
            "Show symbol variants in the same list as the base symbol.",
            "記号の向きや種類の違いも最初の候補一覧に表示します。",
        ),
        ("completion.postfix", "true") => tr(
            "Suggest ways to transform an expression when you type a dot after it.",
            "式の後にピリオドを入力すると、その式に使える操作を表示します。",
        ),
        ("completion.postfix", "false") => tr(
            "Hide postfix shortcuts after a dot.",
            "ピリオドに続けて使う後置補完の候補を非表示にします。",
        ),
        ("completion.postfixUfcs", "true") => tr(
            "Suggest functions that can take the preceding expression as an argument.",
            "直前の式を引数にできる関数を候補に表示します。",
        ),
        ("completion.postfixUfcs", "false") => tr(
            "Hide suggestions that turn an expression into a function call.",
            "直前の式を関数呼び出しに変換する候補を非表示にします。",
        ),
        ("completion.postfixUfcsLeft", "true") => tr(
            "Suggest calls where you can add an argument before the expression.",
            "直前の式より前に引数を追加できる関数呼び出しを提案します。",
        ),
        ("completion.postfixUfcsLeft", "false") => tr(
            "Hide calls that need an argument before the expression.",
            "式の前に引数が必要な候補を非表示にします。",
        ),
        ("completion.postfixUfcsRight", "true") => tr(
            "Suggest calls where you can add an argument after the expression.",
            "直前の式の後ろに引数を追加できる関数呼び出しを提案します。",
        ),
        ("completion.postfixUfcsRight", "false") => tr(
            "Hide calls that need an argument after the expression.",
            "式の後ろに引数が必要な候補を非表示にします。",
        ),
        ("inlayHints.packageVersionStatus", "true") => tr(
            "Show version hints next to imported packages in the editor.",
            "原稿で読み込んだパッケージの横にバージョン情報を表示します。",
        ),
        ("inlayHints.packageVersionStatus", "false") => tr(
            "Hide package version hints without changing any imports.",
            "パッケージの指定はそのままで、バージョン情報の表示を隠します。",
        ),
        ("semanticTokens", "enable") => tr(
            "Use Tinymist’s analysis to color functions and variables by their role.",
            "Tinymist の解析結果に基づいて関数や変数を色分けします。",
        ),
        ("semanticTokens", "disable") => tr(
            "Use the editor’s syntax highlighting without Tinymist’s extra colors.",
            "エディタ標準の構文による色分けだけを使います。",
        ),
        ("compileStatus", "enable") => tr(
            "Receive progress, counts and timing when Tinymist supplies them.",
            "Tinymist から組版の進み具合や文字数、所要時間を受け取ります。",
        ),
        ("compileStatus", "disable") => tr(
            "Stop progress notifications. Page counts and timings may be unavailable.",
            "組版の通知を停止します。ページ数や所要時間を取得できない場合があります。",
        ),
        ("exportTarget", "paged") => tr(
            "Lay out the document as pages for printing and PDF export.",
            "印刷や PDF 出力に適したページ単位で組版します。",
        ),
        ("exportTarget", "html") => tr(
            "Build HTML for the web. Page-specific features may be unavailable.",
            "Web 用に HTML を生成します。ページ単位の機能が使えない場合があります。",
        ),
        ("exportTarget", "bundle") => tr(
            "Build a bundle for a project with multiple outputs.",
            "複数のファイルを出力するプロジェクトで、成果物をまとめて生成します。",
        ),
        ("projectResolution", "singleFile") => tr(
            "Treat the current file as a standalone document unless a main file is pinned.",
            "親原稿を固定していない場合、現在のファイルを単独の原稿として扱います。",
        ),
        ("projectResolution", "lockDatabase") => tr(
            "Use Tinymist’s project records to find the main document for this file.",
            "Tinymist のプロジェクト情報を使って、このファイルを読み込む親原稿を探します。",
        ),
        ("syntaxOnly", "auto") => tr(
            "Let Tinymist decide when to limit analysis to syntax.",
            "構文だけを解析するタイミングを Tinymist に任せます。",
        ),
        ("syntaxOnly", "enable") => tr(
            "Check only syntax. Some completions and diagnostics will be unavailable.",
            "構文だけを解析します。補完やエラー表示の一部が使えなくなります。",
        ),
        ("syntaxOnly", "disable") => tr(
            "Allow full analysis for completions and diagnostics.",
            "補完やエラー表示のために、構文に加えて式の意味も解析します。",
        ),
        ("syntaxOnly", "onPowerSaving") => tr(
            "Limit analysis to syntax while battery saver is on.",
            "省電力モード中だけ解析を構文に限定します。",
        ),
        _ => title,
    };
    let detail = match key {
        "formatterPrintWidth" => format!(
            "{} {value}\n{help}\n{path}",
            tr("Target length", "1行の目安")
        ),
        "formatterIndentSize" => format!(
            "{} {value}\n{help}\n{path}",
            tr("Spaces per level", "スペースの数")
        ),
        _ => format!("{help}\n{path}"),
    };
    ui::Tooltip::with_meta(title, None, detail, cx)
}
