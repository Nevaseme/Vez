# エディタの操作一覧

[English](actions.md) · [基本操作](guide.ja.md) · [機能ガイド](features.ja.md) · [コマンドライン](commands.ja.md) · [設定一覧](settings.ja.md)

ここにある操作は引数を取りません。開いているファイル、選択範囲、ダイアログで指定した内容を使います。`typst::` は Typst 関連の操作をまとめる名前で、`vez::` と同様にそのまま使えます。ターミナルから原稿を処理するには [Vez CLI](commands.ja.md) を使います。

**Ctrl+Shift+P** を押して、パレット名を入力します。`keymap.json` には大文字と小文字を区別して ID を指定します。— の項目には Vez 独自のキー割り当てがありません。`ctrl-k v` は **Ctrl+K** を押し、離してから **V** を押します。ショートカットは対象のファイルで有効です。ユーザーのキー設定が優先されます。

信頼できるローカルフォルダーで、新規ファイルは一度保存してください。プレビュー操作にはプレビューか、それを開ける Typst 原稿が必要です。本文を読み込む執筆ツールはカーソルまたは選択範囲が1か所で、原稿が8 MiB以内のときに使えます。Typst メニューの操作は、保存済みの Typst 原稿から始めます。メニューの経路はメニューバーを展開した場合です。[マウスとツールバーでの操作](features.ja.md#preview)も参照してください。

現在位置へ一度だけ移動するキーを `keymap.json` に追加する例です。

```json
[
  {
    "context": "Editor && extension == typ",
    "bindings": { "ctrl-alt-j": "typst::RevealInPreview" }
  }
]
```

<a id="preview"></a>
## プレビューと移動

| コマンド ID | パレット名 | 既定キー | 用途 | 操作・条件 |
| --- | --- | --- | --- | --- |
| `typst::OpenPreviewToTheSide` | `typst: open preview to the side` | `ctrl-k v`, `f8` | 原稿の横に Live を開く。 | Typst 原稿で「ファイル → Typst → プレビューを開く」。 |
| `typst::PreviewCurrentFile` | `typst: preview current file` | — | 章だけを単独で表示する。 | 対象の Typst 原稿を選ぶ。 |
| `typst::ChoosePreviewDocument` | `typst: choose preview document` | — | 章のプレビューに使う親原稿を選び、記憶する。 | 章を開くか「… → プレビューする原稿を選択」。 |
| `typst::ReferenceList` | `typst: reference list` | — | 図表や式の参照元を調べ、参照を挿入する。 | 執筆パネルを有効にし「… → 図・表・数式」。 |
| `typst::CheckDocument` | `typst: check document` | — | エラー、参照、紙面を点検する。 | 「… → 原稿をチェック」。修正後は再検査する。 |
| `typst::RevealInPreview` | `typst: reveal in preview` | — | 追従の状態を変えずに現在位置へ移動する。 | Live の「… → 現在のカーソル位置を表示」。 |
| `typst::SavePreviewPdf` | `typst: save preview pdf` | — | 組版した PDF を保存する。Live では未保存の編集も含む。 | Live、PDF、Edit PDF の「PDFを保存」。 |
| `typst::TogglePreviewSync` | `typst: toggle preview sync` | — | 原稿のカーソルへの追従を切り替える。 | Live の照準ボタン。 |
| `typst::RefreshPreview` | `typst: refresh preview` | — | プレビューを起動し直す。 | プレビューの「… → 更新」。 |
| `typst::TogglePreviewWindow` | `typst: toggle preview window` | — | プレビューを別ウィンドウに移すか元に戻す。 | 「… → 別ウィンドウで開く」または「ペインに戻す」。 |
| `typst::PreviewPdf` | `typst: preview pdf` | — | 保存した原稿から検索できる PDF を作る。 | 先に保存し、モード → PDF。 |
| `typst::EditPdf` | `typst: edit pdf` | — | PDF の選択箇所から原稿を直す（試験機能）。 | 設定で Edit PDF を有効にし、原稿を保存してモードを選ぶ。 |
| `typst::PreviewDraft` | `typst: preview draft` | — | 一部の画像を仮枠にして組版する。 | 保存後にモード → Draft。 |
| `typst::ToggleLowMemory` | `typst: toggle low memory` | — | 1ページずつの表示と通常表示を切り替える。省メモリ中は Tinymist が停止する。 | 保存後にモード → Low RAM。 |
| `typst::InsertTable` | `typst: insert table` | — | グリッド、クリップボード、CSV、TSV から表を作る。 | Typst 原稿で「… → 表を挿入」。 |
| `typst::OptimizeImage` | `typst: optimize image` | — | 軽量化した画像の複製を原稿から参照する。 | Typst 原稿で「… → 画像を挿入」。 |
| `typst::DocumentOutline` | `typst: document outline` | — | 別の章を含む見出しから移動する。 | 各ファイルを保存して「… → アウトライン」。 |

<a id="writing"></a>
## 執筆と閲覧

| コマンド ID | パレット名 | 既定キー | 用途 | 操作・条件 |
| --- | --- | --- | --- | --- |
| `vez::Chemistry` | `vez: chemistry` | — | 構造式、分子式、モル質量、反応図、分子一覧を挿入・再編集する。 | ローカルの Typst 原稿で「研究ツール → 化学構造式・反応図 (SMILES)」。物質名か SMILES を選択するか、挿入済みの関数にカーソルを置く。 |
| `vez::ResearchTools` | `vez: research tools` | — | グラフ、回帰、数式、模式図、結晶、スペクトル、化学・RDKit を使う。 | 保存先のあるローカルの Typst 原稿で「ファイル → Typst → [研究ツール](features.ja.md#research)」。選択範囲を入力として使えます。 |
| `vez::WritingTools` | `vez: writing tools` | — | 原稿形式に応じた一覧を開き、執筆・研究ツールを検索する。 | ローカルファイルで「ファイル → Typst」または「… → 執筆ツール」。 |
| `vez::NewDocument` | `vez: new document` | — | 組み込みのひな型や既存ファイルから新規作成する。 | 保存先を選ぶ。執筆ツールからも使える。 |
| `vez::Cite` | `vez: cite` | — | 文献を検索して引用を挿入する。 | 執筆ツールの「引用と参考文献」または「… → Citations」。 |
| `vez::OpenReferencePdf` | `vez: open reference pdf` | — | 引用した論文の PDF を開く。 | 引用にカーソルを置き「Open cited PDF」。PDF の関連付けが必要。 |
| `vez::OpenPdf` | `vez: open pdf` | — | PDF を選び既定の表示方法で開く。 | Ctrl+O やプロジェクトパネルからも開ける。 |
| `vez::OpenPdfAlternate` | `vez: open pdf alternate` | `ctrl-alt-o` | 既定と逆の方法で PDF を開く。 | ファイルメニューの「PDFを別ウィンドウで開く」または「PDFをタブで開く」。 |
| `vez::FixSelection` | `vez: fix selection` | — | 名前、括弧、ラベルなどの修正候補を出す。 | 対象にカーソルを置き「Fix at cursor」。 |
| `vez::ConvertLatexMath` | `vez: convert latex math` | — | よく使う LaTeX 数式を Typst に変換する。 | 数式を選択し「Convert LaTeX math selection」。 |
| `vez::ArrangeFigures` | `vez: arrange figures` | — | 図表を移動・拡縮し、原稿に反映する。 | 親原稿で F8 → Live の「… → [図表を配置](features.ja.md#arrange)」。枠内をドラッグして移動、右下で拡縮。 |
| `vez::EditTable` | `vez: edit table` | — | 表を作成・再編集する。 | 「… → 表を編集」。再編集時はこのツールで作った表か、セルを貼り付けた表にカーソルを置く。 |
| `vez::PasteFigure` | `vez: paste figure` | `ctrl-alt-v` | クリップボードの画像を保存し図として挿入する。 | 画像をコピーし「Paste image as figure」。 |
| `vez::Review` | `vez: review` | — | コメントや修正案を付ける。 | 対象を選択し「Review comments and suggestions」。 |
| `vez::SpellCheck` | `vez: spell check` | — | 綴りを確認する。 | 「Check spelling」で言語を選択。Windows の対応辞書が必要。 |
| `vez::ExportDocument` | `vez: export document` | — | ページを PNG・SVG に、選んだファイルを ZIP に書き出す。 | 保存後に「Export pages or source archive」。 |
| `vez::Present` | `vez: present` | — | 全画面で発表する。 | 保存後に「Present saved document」。 |
| `vez::PreviewSavedDocument` | `vez: preview saved document` | `f8` | LaTeX または Quarto の保存済み原稿を組版する。 | 信頼できる .tex または .qmd。別途処理系が必要。 |
| `vez::MarkdownNotes` | `vez: markdown notes` | — | 見出しやリンクの見え方を確認しながらノートを書く。 | Markdown で開き「Apply」で反映。 |
| `vez::LinksAndBacklinks` | `vez: links and backlinks` | — | ノートのリンク先、リンク元、参照切れを調べる。 | Markdown のフォルダーを開く。 |
| `vez::Recovery` | `vez: recovery` | — | 下書きを保存、比較、復元する。 | 「Save or recover draft」。復元後は保存前に確認する。 |

<a id="typst"></a>
## ファイル → Typst

| コマンド ID | パレット名 | 既定キー | 用途 | 操作・条件 |
| --- | --- | --- | --- | --- |
| `vez::CheckManuscript` | `vez: check manuscript` | — | 未保存の章も含めて検査し、診断・引用・見出しへ移動する。 | 信頼済みのプロジェクトでメインの .typ を開いて実行。 |
| `vez::OpenManuscriptReport` | `vez: open manuscript report` | — | [独立 CLI](../core/README.md) の JSON 報告を照合して開く。 | メインの .typ を開いて報告を選択。原稿や設定が違う場合は再検査する。 |
| `vez::CompareManuscriptReport` | `vez: compare manuscript report` | — | 再検査し、前回の報告と引用・測定値の指摘を比較する。 | メインの .typ を開き、比較する過去の JSON を選ぶ。 |
| `vez::DocumentSummary` | `vez: document summary` | — | 文字数、フォント、直近の組版通知の間隔を確認する。 | Typst → 原稿の統計。 |
| `vez::FontBrowser` | `vez: font browser` | — | フォントを探し、名前を挿入する。 | Typst → フォントを探す。 |
| `vez::AddFontDirectory` | `vez: add font directory` | — | ユーザーのフォント検索先を追加する。 | Typst → フォントフォルダーを追加。 |
| `vez::InsertSymbol` | `vez: insert symbol` | — | 記号、記号の参照、数式用の名前を挿入する。 | Typst → 記号を挿入。入力位置に合う形式を選ぶ。 |
| `vez::DocumentLabels` | `vez: document labels` | — | 原稿内のラベルへの参照を挿入する。 | Typst → ラベルの参照を挿入。 |
| `vez::ExportWithTinymist` | `vez: export with tinymist` | — | 形式を選んで書き出すか、文書の要素を抽出する。 | Typst → Tinymistで書き出す。サーバーが必要。 |
| `vez::ShowPdf` | `vez: show pdf` | — | 現在の文書を閲覧用の PDF に出力する。 | Typst → PDFを表示。Tinymist が必要。 |
| `vez::TemplateGallery` | `vez: template gallery` | — | 素材を含むテンプレートからプロジェクトを作る。 | Typst → テンプレートを探す。パッケージと保存先を選ぶ。 |
| `vez::InsertTemplate` | `vez: insert template` | — | テンプレートの主原稿だけを挿入する。 | テンプレートを有効にし、Typst → テンプレートを挿入。 |
| `vez::NewLocalPackage` | `vez: new local package` | — | 名前を付けてローカルパッケージを作る。 | Typst → パッケージ → ローカルパッケージを作成。 |
| `vez::OpenLocalPackage` | `vez: open local package` | — | ローカルパッケージの入口ファイルを開く。 | Typst → パッケージ → ローカルパッケージを開く。 |

<a id="server"></a>
## ファイル → Typst → Tinymist

| コマンド ID | パレット名 | 既定キー | 用途 | 操作・条件 |
| --- | --- | --- | --- | --- |
| `vez::PinMain` | `vez: pin main` | — | 現在の原稿を組版の起点に固定する。 | 親原稿で「メイン原稿に固定」。 |
| `vez::UnpinMain` | `vez: unpin main` | — | 手動で指定した起点を解除する。 | 「メイン原稿の固定を解除」。 |
| `vez::ViewSyntaxTree` | `vez: view syntax tree` | — | 選択範囲またはファイル全体の構文木を見る。 | 選択は1か所。「構文木を表示」。 |
| `vez::CopyAnsiHighlight` | `vez: copy ansi highlight` | — | ANSI 色付きで原稿をコピーする。 | 「ANSI色付きでコピー」。選択がなければ全体。 |
| `vez::DebugTypst` | `vez: debug typst` | — | Tinymist でデバッグを始める。 | 保存して「Typstのデバッグ」。 |
| `vez::ProfileDocument` | `vez: profile document` | — | 組版に時間のかかる処理を調べる。 | 組版時間の分析を有効にし、保存後に「組版時間を測定」。 |
| `vez::ProfileServer` | `vez: profile server` | — | 編集時のサーバー通信を記録する。 | 「言語サーバーの通信を測定」を選び、通知の「記録を終了」を押すと結果が表示されます。 |
| `vez::ServerStatistics` | `vez: server statistics` | — | 作業フォルダー、フォント検索先、サーバー統計を確認する。 | Tinymist 起動中に「サーバーの統計」。 |
| `vez::FileCoverage` | `vez: file coverage` | — | 原稿の実行範囲を調べる。 | 保存して「ファイルのカバレッジ」。 |
| `vez::TestCoverage` | `vez: test coverage` | — | テストを実行してカバレッジを表示する。 | テスト原稿を保存して「テストのカバレッジ」。 |
| `vez::TinymistLog` | `vez: tinymist log` | — | 言語サーバーのログを開く。 | 「言語サーバーのログ」で Tinymist を選ぶ。 |
| `vez::ClearTinymistCache` | `vez: clear tinymist cache` | — | 言語サーバーのキャッシュを消去する。 | 原稿で「Tinymistのキャッシュを消去」。 |
| `vez::RestartTinymist` | `vez: restart tinymist` | — | 現在の原稿の言語サーバーを再起動する。 | 原稿で「Tinymistを再起動」。 |

<a id="app"></a>
## アプリとヘルプ

| コマンド ID | パレット名 | 既定キー | 用途 | 操作・条件 |
| --- | --- | --- | --- | --- |
| `vez::CheckForUpdates` | `vez: check for updates` | — | 新版を確認する。 | インストール版で「ヘルプ」または「☰ → 更新を確認」。 |
| `vez::RestartToUpdate` | `vez: restart to update` | — | 通知済みの新版をダウンロードする。準備済みなら再起動を確認し、新版が未確認なら更新を確認する。 | インストール版で更新準備後に「Update」。 |
| `vez::RestoreOfficialZed` | `vez: restore official zed` | — | 退避した公式 Zed に戻す。 | 置き換え時のみ。「設定 → Vez → 公式 Zed に戻す」。 |
| `vez::OpenUserGuide` | `vez: open user guide` | — | 最初の1ページの作り方を開く。 | ヘルプ → Vez マニュアル → 基本操作。 |
| `vez::OpenFeatureGuide` | `vez: open feature guide` | — | 各機能の使い方を開く。 | ヘルプ → Vez マニュアル → 機能ガイド。 |
| `vez::OpenActionReference` | `vez: open action reference` | — | この一覧を開く。 | ヘルプ → Vez マニュアル → エディタの操作一覧。 |
| `vez::OpenCommandReference` | `vez: open command reference` | — | CLI の使い方を開く。 | ヘルプ → Vez マニュアル → コマンドライン。 |
| `vez::OpenSettingsReference` | `vez: open settings reference` | — | 設定のキーや選択肢を調べる。 | ヘルプ → Vez マニュアル → 設定一覧。 |

<a id="zed"></a>
## Vez が操作を追加・変更した Zed 標準コマンド

| コマンド ID | パレット名 | 既定キー | 用途 | 操作・条件 |
| --- | --- | --- | --- | --- |
| `markdown::OpenPreviewToTheSide` | `markdown: open preview to the side` | `ctrl-k v`, `f8` | Markdown と数式を横に表示する。 | .md、.markdown、.mdwn、.mdc、.mdx を編集中。 |
| `auto_update::Check` | `auto update: check` | — | エディタ本体を含む Vez の更新を確認する。 | インストール版の「ヘルプ → 更新を確認」。 |

旧版のキー設定にある次の ID も有効です。

`zed_typst::CheckForUpdates`, `zed_typst::RestartToUpdate`, `zed_typst::RestoreOfficialZed`
