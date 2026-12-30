// SPDX-License-Identifier: GPL-3.0-or-later
// Display JSON paths on hover without adding a line to every checkbox.
fn writing_help(key: &str, cx: &mut App) -> gpui::AnyView {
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
    ui::Tooltip::with_meta(path, None, tr(description, ja), cx)
}

fn language_help(key: &'static str, cx: &mut App) -> gpui::AnyView {
    let path = if key == "format_on_save" {
        "languages.Typst.format_on_save".to_owned()
    } else {
        format!("lsp.tinymist.settings.{key}")
    };
    let explanation = match key {
        "formatterMode" => tr(
            "Choose the formatter for Typst source files.",
            "Typst の整形に使うツールを選びます。",
        ),
        "format_on_save" => tr(
            "Format the source whenever you save. PDF export is independent.",
            "保存のたびに原稿を整形します。PDF の自動出力とは別の設定です。",
        ),
        "formatterPrintWidth" => tr(
            "Set the target line length for the formatter.",
            "自動整形で折り返す行の長さの目安を指定します。",
        ),
        "formatterIndentSize" => tr(
            "Set the number of spaces per indentation level.",
            "字下げ1段分のスペース数を指定します。",
        ),
        "formatterProseWrap" => tr(
            "Keep manual line breaks, wrap to the target width, or start each sentence on a new line.",
            "段落の改行を維持するか、指定幅または文ごとに折り返します。",
        ),
        "lint.enabled" => tr(
            "Report potential problems even when the document compiles.",
            "組版できる原稿でも、修正を検討した方がよい箇所を知らせます。",
        ),
        "lint.when" => tr(
            "Run lint checks on save or while typing.",
            "静的チェックを保存時に行うか、入力中にも行うか選びます。",
        ),
        "systemFonts" => tr(
            "Allow Tinymist to use fonts installed on this computer.",
            "PC にインストール済みのフォントを組版で使います。",
        ),
        "completion.symbol" => tr(
            "Choose whether to complete a symbol in stages or in one step.",
            "記号の候補を段階的に選ぶか、一度で補完するか選びます。",
        ),
        "completion.postfix" => tr(
            "Offer completions after an expression followed by a dot.",
            "式の後にピリオドを入力すると補完候補を表示します。",
        ),
        "completion.postfixUfcs" => tr(
            "Offer functions that can take the preceding expression as an argument.",
            "直前の式を引数にできる関数を候補に表示します。",
        ),
        "completion.postfixUfcsLeft" => tr(
            "Offer calls with room for an argument before the expression.",
            "直前の式より前に引数を追加できる候補を表示します。",
        ),
        "completion.postfixUfcsRight" => tr(
            "Offer calls with room for an argument after the expression.",
            "直前の式より後ろに引数を追加できる候補を表示します。",
        ),
        "inlayHints.packageVersionStatus" => tr(
            "Show version hints next to imported packages.",
            "読み込むパッケージの横にバージョン情報を表示します。",
        ),
        "semanticTokens" => tr(
            "Color identifiers according to their role in the document.",
            "関数や変数の役割に応じて原稿を色分けします。",
        ),
        "compileStatus" => tr(
            "Let Tinymist report compilation progress to the editor.",
            "組版の進行状況を Tinymist からエディタに通知します。",
        ),
        "exportTarget" => tr(
            "Choose paged output, HTML or a bundle for Tinymist exports.",
            "Tinymist の出力形式をページ形式、HTML、バンドルから選びます。",
        ),
        "projectResolution" => tr(
            "Choose how Tinymist identifies the project for each source file.",
            "原稿が属するプロジェクトを Tinymist が判定する方法を選びます。",
        ),
        "syntaxOnly" => tr(
            "Limit analysis to syntax. Some completions and diagnostics may be unavailable.",
            "解析を構文に限定します。一部の補完や診断が使えなくなります。",
        ),
        _ => "Tinymist",
    };
    ui::Tooltip::with_meta(path, None, explanation, cx)
}
