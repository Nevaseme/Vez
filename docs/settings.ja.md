# 設定一覧

[English](settings.md) · [基本操作](guide.ja.md) · [機能ガイド](features.ja.md) · [エディタの操作一覧](actions.ja.md) · [コマンドライン](commands.ja.md)

**Ctrl+, → General（全般）→ Vez** を開きます。項目にマウスを合わせると説明と JSON キーを確認できます。まず「ステータスバー」の「ページ数」をオンにして、Typst のプレビューを開いてみてください。画面の下にページ数が表示されます。チェックを外すと初期状態に戻ります。

**settings.json を編集** で選択中の設定ファイルを開けます。表のドットは JSON の階層を示します。次の例では入力中にプレビューを移動させず、クリック時だけ追従し、ページ数を表示します。

```json
{
  "vez": {
    "preview": { "click_only": true },
    "status": { "pages": true }
  }
}
```

既存の設定ファイルには必要な項目だけを追加してください。画面で変えた内容はファイルにも反映され、JSON を保存すると画面も更新されます。キーを消すと上位の設定を引き継ぎます。画面から継承値に戻した項目は保存されません。上位の値と異なる場合は、初期値と同じ値でも上書きが残ります。

- **ユーザー設定**。`vez.*` は全プロジェクト共通です。ステータスバーや執筆パネルの中身を選ぶには、本体の表示もオンにしてください。
- **プロジェクト設定**。設定画面でプロジェクトを選ぶと、出力先とフォントを変更できます。`lsp.tinymist.settings` と `languages.Typst` は `.zed/settings.json` から原稿ごとに上書きできます。表の初期値は継承前の画面上の値です。`unset` は未指定を、数値の選択肢は画面から選べる値を示します。
- **警告が出たとき**。指摘されたキーを直すか削除します。例えば `"follow": "true"` の引用符を外し、`"follow": true` にします。他の有効な Vez 設定は反映されます。Tinymist は画面の選択肢以外の値を受け付ける場合もあります。
- **キー割り当て** は [keymap.json](actions.ja.md) で変更します。標準のエディタ設定については [Zed の設定一覧](https://zed.dev/docs/reference/all-settings)も参照してください。

<a id="preview"></a>
## 表示言語とプレビュー

| JSON キー | 型 | 初期値 | 選択肢 | 効果 |
| --- | --- | --- | --- | --- |
| `vez.japanese_ui` | boolean | `false` | `true`, `false` | メニューや設定のうち対応している部分を日本語にします（試験機能）。 |
| `vez.preview.follow` | boolean | `true` | `true`, `false` | Live を開いたときに、原稿のカーソルに追従します。 |
| `vez.preview.always_follow` | boolean | `false` | `true`, `false` | カーソルを動かすたびに該当する行を Live の中央に表示します。手動でスクロールした後は、次に原稿を操作すると中央に戻ります。 |
| `vez.preview.pause_on_scroll` | boolean | `true` | `true`, `false` | 手動でスクロールしたら追従を一時停止します。照準ボタンで再開できます。 |
| `vez.preview.click_only` | boolean | `false` | `true`, `false` | 原稿をクリックしたときだけ追従します。入力や矢印キーでは移動しません。 |
| `vez.preview.source_double_click` | string | `select_word` | `select_word`, `reveal_once`, `resume_follow` | 順に、単語を選択、追従の状態を保って Live の中央に表示、中央に表示して追従をオン。移動を選んだ場合、文字の選択はドラッグで行います。 |
| `vez.preview.cursor_ring` | boolean | `true` | `true`, `false` | 原稿のカーソルに対応する位置に短時間だけ丸を表示します。 |
| `vez.preview.save_only` | boolean | `false` | `true`, `false` | Live を保存時だけ更新します。PDF の自動出力は別に選びます。 |
| `vez.preview.partial` | boolean | `true` | `true`, `false` | 長い原稿で表示中のページを優先して描画します。 |
| `vez.preview.dark` | boolean | `false` | `true`, `false` | Live と PDF の表示を暗くします。出力ファイルの色は変わりません。 |
| `vez.preview.draft` | boolean | `true` | `true`, `false` | 重い図を仮枠に置き換える Draft をモード一覧に表示します。 |
| `vez.preview.low_ram` | boolean | `true` | `true`, `false` | 1ページずつ表示する Low RAM を選べるようにします。使用中は Tinymist と PDF の自動出力が止まります。 |
| `vez.preview.auto_root` | boolean | `true` | `true`, `false` | 章だけを開いたときも、その章を読み込む原稿を探して全体を表示します。 |

<a id="pdf"></a>
## PDF の閲覧と書き出し

| JSON キー | 型 | 初期値 | 選択肢 | 効果 |
| --- | --- | --- | --- | --- |
| `vez.pdf.separate_window` | boolean | `false` | `true`, `false` | PDF を別ウィンドウで開きます。Ctrl+Alt+O は既定と逆の開き方になります。 |
| `vez.pdf.edit` | boolean | `false` | `true`, `false` | 組版した PDF から Typst 原稿を修正するモードを有効にします（試験機能）。 |
| `vez.pdf.after_pdf` | string | `ask` | `ask`, `save`, `vez`, `system` | PDF を手動で書き出した後、毎回確認、保存のみ、Vez で開く、既定アプリで開く、から選びます。 |
| `vez.pdf.after_png` | string | `save` | `save`, `vez`, `system` | PNG を書き出した後、保存のみ、Vez で開く、既定アプリで開く、から選びます。 |
| `vez.pdf.after_svg` | string | `save` | `save`, `vez`, `system` | SVG を書き出した後、保存のみ、Vez で開く、既定アプリで開く、から選びます。 |
| `vez.pdf.context_export` | boolean | `true` | `true`, `false` | ファイル一覧で原稿を右クリックし、保存済みの内容を書き出せます。 |

<a id="writing"></a>
## 執筆と画像

保存先は `figures/plots` のような相対パスで、区切りには `/` を使います。`..` は指定できません。

| JSON キー | 型 | 初期値 | 選択肢 | 効果 |
| --- | --- | --- | --- | --- |
| `vez.writing.doi_paste` | string | `text` | `text`, `cite`, `references` | DOIをそのまま貼る、本文に引用する、参考文献だけに追加する。変換時は未登録のDOIをdoi.orgに送信します。`.bib` の更新前に確認します。原稿の取り消し操作で文献は削除されません。 |
| `vez.writing.bibliography_style` | string | `ieee` | `ieee`, `apa`, `chicago`, `mla` | 新しく作る参考文献の書式。原稿に既にある書式指定を優先します。 |
| `vez.writing.image_folder` | string | `""` | — | 貼り付け画像の保存先を相対パスで指定します。空欄なら基準フォルダーの直下に保存します。 |
| `vez.writing.template` | boolean | `true` | `true`, `false` | 新しい原稿を書くときにテンプレートを選べます。 |
| `vez.writing.paste_project` | boolean | `false` | `true`, `false` | 画像の保存先を、原稿のあるフォルダーからプロジェクトのルート基準に変えます。 |
| `vez.writing.paste_tables` | boolean | `true` | `true`, `false` | 空行に貼り付けた表計算のセル範囲を、編集できる Typst の表に変換します。 |
| `vez.writing.drag_contents` | boolean | `false` | `true`, `false` | Live で図表をドラッグ中、枠内に図表の中身も表示します。 |
| `vez.writing.paste` | boolean | `true` | `true`, `false` | 貼り付けた画像を保存し、原稿に画像を表示するコードを挿入します。 |
| `vez.writing.drop_files` | boolean | `true` | `true`, `false` | 対応するファイルを原稿にドロップすると、表示に必要なコードを挿入します。 |
| `vez.writing.comments` | boolean | `true` | `true`, `false` | 行コメントの途中で Enter を押すと、次の行にも // を付けます。 |
| `vez.writing.chemistry` | boolean | `true` | `true`, `false` | 信頼したローカルの Typst 原稿で SMILES の入力候補を表示し、本文直下の呼び出しにインポートを補います。オフでも執筆ツールと既存の原稿は使えます。 |
| `vez.writing.plots` | boolean | `false` | `true`, `false` | CSV・Excel・MATLAB の数値列からグラフを作ります。[研究ツール](features.ja.md#research)で追加・削除できます。 |
| `vez.writing.regression` | boolean | `false` | `true`, `false` | 多項式・指数・ガウス曲線を数値データに当てはめます。[研究ツール](features.ja.md#research)で追加・削除できます。 |
| `vez.writing.algebra` | boolean | `false` | `true`, `false` | 式の微分・積分・方程式の求解・式変形を行います。[研究ツール](features.ja.md#research)で追加・削除できます。 |
| `vez.writing.diagrams` | boolean | `false` | `true`, `false` | Mermaid と DOT の図をこの PC で作成します。[研究ツール](features.ja.md#research)で追加・削除できます。 |
| `vez.writing.crystals` | boolean | `false` | `true`, `false` | CIF から単位格子図と粉末回折ピークを作成します。[研究ツール](features.ja.md#research)で追加・削除できます。 |
| `vez.writing.spectra` | boolean | `false` | `true`, `false` | JCAMP-DX や 2 列のデータから IR・ラマン・NMR スペクトルを描きます。[研究ツール](features.ja.md#research)で追加・削除できます。 |
| `vez.writing.rdkit` | boolean | `false` | `true`, `false` | 「研究ツール」で RDKit による描画と物性計算を有効にします。ファイルの取得・削除は[執筆ツール](features.ja.md#chemistry)から行います。オフにしてもファイルは残ります。 |
| `vez.writing.lists` | boolean | `true` | `true`, `false` | 箇条書きで Enter を押すと、次の項目を続けられます。 |
| `vez.writing.profile` | boolean | `true` | `true`, `false` | 組版に時間のかかる箇所を調べられます。 |

<a id="status"></a>
## ステータスバー

| JSON キー | 型 | 初期値 | 選択肢 | 効果 |
| --- | --- | --- | --- | --- |
| `vez.status.enabled` | boolean | `true` | `true`, `false` | 原稿を開いたとき、画面下部に選んだ情報を表示します。 |
| `vez.status.compile_state` | boolean | `true` | `true`, `false` | 組版中か、エラーがあるかをステータスバーに表示します。 |
| `vez.status.characters` | boolean | `false` | `true`, `false` | ステータスバーで文字数を確認できます。 |
| `vez.status.words` | boolean | `false` | `true`, `false` | ステータスバーで単語数を確認できます。 |
| `vez.status.pages` | boolean | `false` | `true`, `false` | 組版後のページ数をステータスバーに表示します。 |
| `vez.status.source_name` | boolean | `false` | `true`, `false` | どのファイルを組版しているかをステータスバーに表示します。 |

<a id="panel"></a>
## 執筆パネル

| JSON キー | 型 | 初期値 | 選択肢 | 効果 |
| --- | --- | --- | --- | --- |
| `vez.panel.enabled` | boolean | `true` | `true`, `false` | プレビュー内で見出しや文献などを探すパネルを使えます。 |
| `vez.panel.headings` | boolean | `true` | `true`, `false` | 見出しの一覧から該当する節へ移動できます。 |
| `vez.panel.labels` | boolean | `true` | `true`, `false` | ラベルの付いた図表や数式を一覧に表示します。 |
| `vez.panel.citations` | boolean | `true` | `true`, `false` | 文献を探して原稿に引用を挿入できます。 |
| `vez.panel.symbols` | boolean | `true` | `true`, `false` | 記号を探して原稿に挿入できます。 |

<a id="checks"></a>
## 原稿のチェック

| JSON キー | 型 | 初期値 | 選択肢 | 効果 |
| --- | --- | --- | --- | --- |
| `vez.checks.missing_fonts` | boolean | `true` | `true`, `false` | 原稿の統計で、指定したフォントが見つからない場合に知らせます。 |
| `vez.checks.unused` | boolean | `true` | `true`, `false` | 本文から参照されていないラベルを探します。 |
| `vez.checks.uncited` | boolean | `true` | `true`, `false` | 文献リストのうち、原稿で引用していない項目を探します。 |
| `vez.checks.broken` | boolean | `true` | `true`, `false` | 参照先が見つからない箇所を探します。 |
| `vez.checks.todos` | boolean | `true` | `true`, `false` | 原稿チェックで TODO などの書きかけの箇所を探します。 |
| `vez.checks.units` | boolean | `true` | `true`, `false` | 数値と単位の間で空白の入れ方が混在していないか確認します。 |
| `vez.checks.layout` | boolean | `true` | `true`, `false` | 原稿チェックにPDFのレイアウト確認を含めます。 |

<a id="format"></a>
## 整形と静的チェック

| JSON キー | 型 | 初期値 | 選択肢 | 効果 |
| --- | --- | --- | --- | --- |
| `lsp.tinymist.settings.formatterMode` | string | `typstyle` | `typstyle`, `typstfmt`, `disable` | Typst の整形に使うツールを選びます。 |
| `languages.Typst.format_on_save` | string | `on` | `on`, `off` | 保存のたびに原稿を整形します。PDF の自動出力とは別の設定です。 |
| `lsp.tinymist.settings.formatterPrintWidth` | integer | `120` | `80`, `100`, `120`, `160` | 自動整形で折り返す行の長さの目安を指定します。 |
| `lsp.tinymist.settings.formatterIndentSize` | integer | `2` | `2`, `4`, `8` | 字下げ1段分のスペース数を指定します。 |
| `lsp.tinymist.settings.formatterProseWrap` | string | `none` | `none`, `fill`, `sentence` | 段落の改行を維持するか、指定幅または文ごとに折り返します。 |
| `lsp.tinymist.settings.lint.enabled` | boolean | `false` | `true`, `false` | 組版できる原稿でも、修正を検討した方がよい箇所を知らせます。 |
| `lsp.tinymist.settings.lint.when` | string | `onSave` | `onSave`, `onType` | 静的チェックを保存時に行うか、入力中にも行うか選びます。 |

<a id="completion"></a>
## 補完と色分け

| JSON キー | 型 | 初期値 | 選択肢 | 効果 |
| --- | --- | --- | --- | --- |
| `lsp.tinymist.settings.completion.symbol` | string | `step` | `step`, `stepless` | 記号の候補を段階的に選ぶか、一度で補完するか選びます。 |
| `lsp.tinymist.settings.completion.postfix` | boolean | `true` | `true`, `false` | 式の後にピリオドを入力すると補完候補を表示します。 |
| `lsp.tinymist.settings.completion.postfixUfcs` | boolean | `true` | `true`, `false` | 直前の式を引数にできる関数を候補に表示します。 |
| `lsp.tinymist.settings.completion.postfixUfcsLeft` | boolean | `true` | `true`, `false` | 直前の式より前に引数を追加できる候補を表示します。 |
| `lsp.tinymist.settings.completion.postfixUfcsRight` | boolean | `true` | `true`, `false` | 直前の式より後ろに引数を追加できる候補を表示します。 |
| `lsp.tinymist.settings.inlayHints.packageVersionStatus` | boolean | `true` | `true`, `false` | 読み込むパッケージの横にバージョン情報を表示します。 |
| `lsp.tinymist.settings.semanticTokens` | string | `enable` | `enable`, `disable` | 関数や変数の役割に応じて原稿を色分けします。 |

<a id="project"></a>
## 組版・出力先・フォント

| JSON キー | 型 | 初期値 | 選択肢 | 効果 |
| --- | --- | --- | --- | --- |
| `lsp.tinymist.settings.systemFonts` | boolean | `true` | `true`, `false` | PC にインストール済みのフォントを組版で使います。 |
| `lsp.tinymist.settings.compileStatus` | string | `enable` | `enable`, `disable` | 組版の進行状況を Tinymist からエディタに通知します。 |
| `lsp.tinymist.settings.exportTarget` | string | `paged` | `paged`, `html`, `bundle` | Tinymist の出力形式をページ形式、HTML、バンドルから選びます。 |
| `lsp.tinymist.settings.projectResolution` | string | `singleFile` | `singleFile`, `lockDatabase` | 原稿が属するプロジェクトを Tinymist が判定する方法を選びます。 |
| `lsp.tinymist.settings.syntaxOnly` | string | `auto` | `auto`, `enable`, `disable`, `onPowerSaving` | 解析を構文に限定します。一部の補完や診断が使えなくなります。 |
| `lsp.tinymist.settings.exportPdf` | string | `never` | `never`, `onDocumentHasTitle`, `onSave`, `onType` | 順に手動、タイトルがある原稿のみ、保存時（自動保存を含む）、入力時。Low RAM では自動出力が止まります。 |
| `lsp.tinymist.settings.outputPath` | string | `$root/$dir/$name` | `$root/$dir/$name`, `$root/target/$dir/$name` | 自動出力先を原稿の隣か target 配下にします。プロジェクトごとにフォルダーも選べます。 |
| `lsp.tinymist.settings.typstExtraArgs` | string[] | `unset` | — | Tinymist 追加引数。原稿検査は `--package-path` と `--package-cache-path` だけを読み取ります。Live と同じ格納先にするには絶対パスを指定します。 |
| `lsp.tinymist.settings.fontPaths` | string[] | `unset` | — | 追加のフォントフォルダー。全体には「フォントフォルダーを追加」を使い、プロジェクトごとには設定画面から追加・一時停止します。 |
| `lsp.tinymist.settings.vezDisabledFonts` | string[] | `unset` | — | プロジェクト専用。無効にしたフォントのパスを Vez が保持します。再開は設定画面から行います。 |
| `lsp.tinymist.settings.inputs` | object | `unset` | — | `sys.inputs` で読める文字列の組を JSON で渡します。原稿固有の値はプロジェクト側に指定します。 |
| `lsp.tinymist.settings.rootPath` | string | `unset` | — | 自動判定が合わないときに Tinymist のルートフォルダーを JSON で指定します。組版する親原稿の選択とは別です。 |

<a id="examples"></a>
## このプロジェクトだけ保存時に PDF を出力する

次の内容を `.zed/settings.json` に追加します。フォルダー直下の `report.typ` を **Ctrl+S** で保存し、`target/report.pdf` を確認してください。

```json
{
  "lsp": {
    "tinymist": {
      "settings": {
        "exportPdf": "onSave",
        "outputPath": "$root/target/$dir/$name"
      }
    }
  }
}
```

<a id="local"></a>
## この PC に保存される項目

インストール方法、自動更新、Setup の言語、直前の版はインストール先に紐付きます。[設定 → Vez](features.ja.md#install) または Setup から操作します。現在の追従状態、PDF の閲覧位置・注釈、下書き、章ごとの親原稿の選択は、ユーザー設定とは別に管理されます。
