# Vez コマンドライン

[English](commands.md) · [基本操作](guide.ja.md) · [機能ガイド](features.ja.md) · [エディタの操作一覧](actions.ja.md) · [設定一覧](settings.ja.md)

Windows 同梱版・macOS / Linux 試験版・[独立 CLI](../core/README.md) は原稿の検査と組版に同じ Rust 実装を使います。独立 CLI にはエディタと PDF ワーカーが含まれません。

原稿のあるフォルダーから `vez check report.typ` を実行すると、PDF を書き換えずにエラーと警告を確認できます。`--json` を付けると、AI エージェントやスクリプトが修正すべきファイルと行を読み取れます。

<a id="setup"></a>
## PowerShell で使い始める

Vez 0.3.13 以降には `bin\vez.exe` が付属します。次の2行でインストール先を調べ、今のターミナルで `vez` を使えるようにします。既定の場所から移した場合も同じです。

```powershell
$dir = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Nevaseme.ZedTypst').InstallLocation
$env:Path = "$dir\bin;$env:Path"
vez --version
vez --help
```

毎回使う場合は Windows の「環境変数」で、ユーザーの `Path` に `$dir\bin` の実際のパスを追加し、ターミナルや AI ツールを起動し直します。既定では `%LOCALAPPDATA%\Programs\Vez\bin` です。Setup は `Path` を変更しません。インストール先の直下にある `Vez.exe` はエディタの起動用です。

<a id="commands"></a>
## コマンド

`vez コマンド 引数 [オプション]` の順で実行します。パスを受け取るコマンドの引数は1つです。`SOURCE` は保存済みの `.typ`、`PDF` は `.pdf`、`PATH` は既存のファイルかフォルダーです。相対パスは現在の作業フォルダーを基準にします。空白のある名前は `"第 1 章.typ"` のように囲みます。

| コマンド | 引数 | 指定できるオプション | 用途 | 例 |
| --- | --- | --- | --- | --- |
| `capabilities` | — | `--json` | 実行可能なコマンド、オプション、同梱ツールを調べる。 | `vez capabilities --json` |
| `open` | `PATH` | `--json` | Vez でファイルやフォルダーを開く。 | `vez open .` |
| `preview` | `SOURCE` | `--json` | 原稿を開き、F8 と同じプレビューを依頼する。 | `vez preview report.typ` |
| `compile` | `SOURCE` | `--output`, `--pdf-standard`, `--root`, `--input`, `--font-path`, `--ignore-system-fonts`, `--tinymist`, `--package-path`, `--package-cache-path`, `--json` | 組版に成功したら PDF を作成または置換する。 | `vez compile report.typ -o draft.pdf` |
| `check` | `SOURCE` | `--root`, `--input`, `--font-path`, `--ignore-system-fonts`, `--layout`, `--render-issues`, `--pdf-standard`, `--tinymist`, `--package-path`, `--package-cache-path`, `--source-only`, `--profile`, `--checks`, `--strict`, `--compare`, `--json` | 組版してエラーと警告を調べる。出力用の PDF は残さない。 | `vez check report.typ --json` |
| `render` | `PDF` | `--pages`, `--dpi`, `--crop`, `--output`, `--json` | 指定したページを PNG に書き出す。同梱の PDF ワーカーが必要。 | `vez render draft.pdf --pages 1,3-5 -o images` |
| `inspect` | `PDF` | `--layout`, `--json` | PDF のページ数としおりを読み取る。 | `vez inspect draft.pdf --layout` |
| `fix` | `SOURCE` | `--root`, `--bib`, `--dry-run`, `--apply`, `--only`, `--expect-sha256`, `--json` | DOI の表記を確認し、明示した場合だけ書誌を更新する。 | `vez fix report.typ --dry-run --json` |
| `refs` | `SOURCE` | `--root`, `--bib`, `--unused`, `--duplicates`, `--context`, `--verify`, `--retractions`, `--suggest-fixes`, `--offline-cache`, `--json` | BibTeX・Hayagriva YAML の各文献が原稿に引用されているか調べる。 | `vez refs report.typ --unused` |
| `evidence` | `SOURCE` | `--root`, `--key`, `--query`, `--pdf`, `--json` | ローカルの原典 PDF を検索し、記録した抜粋を照合する。同梱の PDF ワーカーが必要。 | `vez evidence report.typ --key survey --query "control group" --json` |
| `outline` | `SOURCE` | `--root`, `--json` | 見出しをファイル名、行番号、階層とともに列挙する。 | `vez outline report.typ` |
| `stats` | `SOURCE` | `--root`, `--input`, `--font-path`, `--ignore-system-fonts`, `--tinymist`, `--package-path`, `--package-cache-path`, `--json` | 組版結果からページ数、文字数、単語数を求める。 | `vez stats report.typ --json` |

`open` と `preview` は Vez が有効なときに使えます。成功はエディタが要求を受け付けたことを示します。プレビューの描画完了や組版の成功を待つには適しません。信頼の確認が出たら原稿の出所を確認してください。

ほかのコマンドはエディタを起動しません。ディスクに保存した内容を使い、未保存の編集やエディタの設定は読みません。章を分けて書いている場合、論文全体を組版するファイルを指定してください。`--root` はファイルの探索範囲を指定します。

<a id="options"></a>
## オプション

値は空白で区切ります。`…` の付いたものは、オプション名から繰り返して指定できます。`vez compile --help` のように個別の使い方も確認できます。

| オプション | 短縮形 | 値 | 省略時 | 効果 |
| --- | --- | --- | --- | --- |
| `--output` | `-o` | `PATH` | 原稿と同名の PDF または現在のフォルダー | `compile` は既存フォルダーの PDF、`render` は出力フォルダーか単一の PNG を指定。指定した場所の同名の出力を置き換える。 |
| `--pages` | — | `SPEC` | `1` | 1 始まりで `1,3-5` のように最大 32 ページを指定。重複は不可。 |
| `--dpi` | — | `DPI` | `144` | 解像度は 72～300 dpi。ページ全体で幅 3,072、高さ 16,384 ピクセルまで。 |
| `--crop` | — | `L,T,R,B` | ページ全体 | 左上を原点にポイント単位で左、上、右、下を指定。 |
| `--pdf-standard` | — | `STANDARD` | 指定なし | 組版時に PDF の規格を指定する。例は `a-2b`（PDF/A-2b）と `ua-1`（PDF/UA-1）。プロファイルの `pdfStandard` と同じ値を使用。 |
| `--render-issues` | — | `DIR` | 出力なし | `check --layout` の警告ページを最大 16 枚、位置が分かる場合は赤枠付きで出力。`renderedPages` にページ番号と出力先を記録。 |
| `--root` | — | `DIR` | 原稿があるフォルダー | プロジェクトの最上位フォルダー。原稿と参照する文献ファイルをこの中に置く。 |
| `--input` | — | `KEY=VALUE` … | 追加なし | `sys.inputs` に文字列を渡す。キーは重複不可。 |
| `--font-path` | — | `DIR` … | 追加なし | フォントの検索先に既存のフォルダーを加える。 |
| `--ignore-system-fonts` | — | — | システムフォントも検索 | システムフォントの自動検索を止める。 |
| `--layout` | — | — | 検査なし | 文字の重なりやはみ出し、紙端の図表、ページ末の見出しの候補をページ別に警告。 |
| `--bib` | — | `BIB` … | `#bibliography(…)` から検出 | 指定した `.bib`、`.yaml`、`.yml` だけを調べる。 |
| `--key` | — | `KEY` | 必須 | 原典の文献を一意に識別する引用キーを指定する。 |
| `--query` | — | `TEXT` | 登録済みの抜粋を照合 | 原典 PDF の文字層を検索し、一致位置を最大32ページ分返す。 |
| `--pdf` | — | `FILE` | 登録済みの PDF または文献に添付した PDF | プロジェクト内の相対パスで原典 PDF を指定する。 |
| `--unused` | — | — | 全件 | 引用が見つからなかった文献だけを表示。 |
| `--verify` | — | — | 照合しない | 書誌の識別子、またはタイトルと第一著者姓と年を外部サービスで照合する。 |
| `--retractions` | — | — | 省略 | DOI の撤回情報を OpenAlex でも照合する。 |
| `--suggest-fixes` | — | — | 省略 | 確認用の変更候補を表示する。書き込みは行わない。 |
| `--offline-cache` | — | — | 省略 | 照合済みのキャッシュだけを使う。通信しない。 |
| `--dry-run` | — | — | 有効 | ファイルを変更せずに統合差分を表示する。 |
| `--apply` | — | — | 無効 | 書誌を再検査して 1 ファイルを一括置換する。 |
| `--only` | — | `CODES` | 全種類 | 適用する修正コードをカンマで区切る。 |
| `--expect-sha256` | — | `HASH` | 省略 | 適用時に確認済みの SHA-256 との一致を要求する。 |
| `--context` | — | — | 省略 | 各文献の引用位置、見出しの階層、引用を含む文と前後の原稿を含める。 |
| `--duplicates` | — | — | 全件 | キーの重複と、識別子または題名・年・筆頭著者が一致する文献をまとめる。 |
| `--profile` | — | `NAME_OR_PATH` | なし | 投稿規定名またはプロジェクト内の JSON の相対パス。 |
| `--checks` | — | `NAMES` | `default` | カンマ区切りで検査を選ぶ。 |
| `--strict` | — | — | 警告を許容 | 警告があれば終了コード 1 を返す。 |
| `--source-only` | — | — | 組版する | 原稿と依存関係を検査する。`--layout` と併用不可。 |
| `--compare` | — | `JSON` | 比較なし | 同じメイン原稿の以前の報告と比較する。 |
| `--tinymist` | — | `FILE` | 同梱版 | 自分で選んだ信頼できる実行ファイルを使う。 |
| `--package-path` | — | `DIR` | Typst のデータ領域 | インストール済みパッケージの検索先。相対指定はルート基準。 |
| `--package-cache-path` | — | `DIR` | Typst のキャッシュ | 取得済みパッケージの検索先。相対指定はルート基準。 |
| `--json` | — | — | 通常のテキスト | 成功時も失敗時も標準出力に UTF-8 の JSON を1件返す。 |
| `--help` | `-h` | — | 通常実行 | `vez --help` または `vez コマンド --help`。ほかの引数は不要。 |
| `--version` | `-V` | — | 通常実行 | `vez --version` で現在選択している Vez の版を表示。 |
| `--` | — | — | オプションを解釈 | 最後の1つをパスとして扱う。例は `vez check -- -draft.typ`。 |

```powershell
vez compile chapters/report.typ --root . --input mode=draft --input lang=ja --font-path fonts -o draft.pdf
vez refs chapters/report.typ --root . --bib refs.bib --bib books.bib --unused
```

<a id="automation"></a>
## AI やスクリプトで原稿を確認する

最初に `vez capabilities --json` を実行します。`companions.pdf` が `true` の場合は `--layout` で組版結果も検査できます。リポジトリや報告に書かれた実行ファイルを自動で選ばず、変更前後で同じ入力変数・フォント・パッケージを使ってください。

```powershell
vez check report.typ --layout --json > before.json
$report = Get-Content before.json -Raw | ConvertFrom-Json
$report.diagnostics | Format-Table code, severity, path, line, column, page, message
# 原稿を修正して保存した後
vez check report.typ --layout --compare before.json --json > after.json
```

`check` は `rules` が `manuscript/4` の報告を出力します。`main` と `diagnostics[].path` はプロジェクト相対です。行・Unicode 文字列の列・ページ番号は1から始まります。PDF の警告は `origin` が `vez-pdf` で、`bounds` はページ左上からポイント単位の左・上・右・下です。`pages` は検査したページ数、`coverage.layout` は `checked`、`not_run`、`unverifiable` のいずれかです。`vez: open manuscript report` は手元で検査を再実行し、一致した報告だけを開きます。

終了コード `0` は検査完了、`1` はエラー検出、`2` は引数・実行環境の問題、`3` は検査範囲の不足です。`ok` だけで論文の正しさは判断できません。`coverage` と `findings` を読み、原典と主張の対応は著者が判断します。`@local` と `@preview` は取得済みの版を使用し、見つからない場合は `VEZ_PACKAGE_UNAVAILABLE` が出ます。

`open`、`preview`、`inspect`、`refs`、`outline`、`stats` は `result` にそれぞれ依頼内容、PDF 情報、文献、見出し、組版統計を返します。`compile` は検査と入力ファイルの再照合が成功してから PDF を置き換えます。

<a id="verification"></a>
### 書誌だけを照合・修正する

`refs --verify` と `fix` は、指定した原稿と同じフォルダーにある唯一の `.bib`、`.yaml`、`.yml` を選びます。候補が複数ある場合は `--bib` を指定します。原稿本文と添付 PDF は読みません。`--context`、`--unused`、`--duplicates` は通常の `refs` で使います。

`vez refs report.typ --bib refs.bib --verify --retractions --suggest-fixes --json` は、OS の curl で Crossref、OpenAlex、PubMed、arXiv の該当サービスに問い合わせます。送る書誌項目は DOI、PMID、arXiv ID のいずれかです。識別子がない場合のみ正規化したタイトル、第一著者姓、年を送ります。通信は 1 件 10 秒、全体 60 秒までです。Windows はシステムディレクトリ、macOS と Linux は `/usr/bin/curl` を使います。

`entries[].status` は `verified`、`mismatch`、`preprint_published`、`retracted`、`not_found`、`network_error` のいずれかです。`not_found` だけで架空の文献と断定できません。`complete: false` なら `reason` を調べます。`--offline-cache` を加えると `.vez/cache/refs-verify.json` だけを参照します。`--retractions` の有無でキャッシュを分けます。記録時点は `checkedAtUnix`、未取得は `cache_miss` です。キャッシュと差分には書誌情報が含まれます。

`vez fix report.typ --bib refs.bib --json` は `result.diff` と元ファイルの `result.sha256` を返します。`VEZ_DOI_URL` は DOI 欄の URL を識別子に、`VEZ_DOI_LINK` は URL 欄の旧リンクを `https://doi.org/` 形式に直します。大文字と小文字は保持します。対象は直接記述した値だけです。外部サービスの提案や本文の数値は適用しません。差分を確認した後でのみ、同じ引数に `--apply --expect-sha256 HASH` を追加してください。`HASH` は先ほどのハッシュに置き換えます。[執筆エージェント向けの手順](skills/vez-manuscript/SKILL.md)も参照してください。

<a id="submission"></a>
### 文献と投稿規定

`refs --context` には原稿の一部や文献のパスが含まれます。AI に渡す前に共有範囲を確認してください。動的な引用を取りこぼす可能性があるときは `used` が `null` になり、`--unused` には含めません。重複候補は著者が確認します。

既定の検査は `draft`、`captions`、`hardcoded-refs`、`units`、`unused-labels` です。参照のない重複ラベルも調べるには `--checks default,duplicate-labels` を指定します。`--compare` の `diagnosticDiff` は行番号の移動を無視します。検査条件や範囲が違うときは `comparable` が `false` になります。

`check --layout` は、一度の組版で得た PDF のしおりと本文、内部リンク周辺の文字を照合します。`headings`、`references`、`labels` の `page` は 1 始まりです。同名見出し、未参照ラベル、前後の文脈が一致しない参照などは `null` になり、`coverage.pageMapping` は `unverifiable` になります。図表が初出参照より前か 3 ページ以上後にあると `VEZ_FLOAT_DRIFT` で知らせます。

`vez check report.typ --layout --render-issues review --json` は警告ページを `review/page-0001.png` などに保存します。画像の出力先は再検証時に使いません。`vez render draft.pdf --pages 2 --crop 40,60,320,220 -o detail.png` で個別の範囲も確認できます。画像は 1 枚 16,777,216 ピクセル、1 回の実行で合計 134,217,728 ピクセルが上限です。既存の PNG は出力先を明示した場合に置き換えます。

`VEZ_LOW_DPI_IMAGE` は表示寸法から求めた実効解像度が 150 dpi 未満の場合に出ます。プロファイルの `minImageDpi` で変更できます。`VEZ_FONT_FALLBACK` は不明なフォント、または単一の静的な第一候補が PDF 内で確認できない場合に出ます。個々の字形の有無は判定しません。`pdfStandard` は Tinymist の組版時に適用します。

投稿先ごとの規定を `.vez/profiles/journal.json` に保存する例です。`schema` と1つ以上の検査項目が必要です。

```json
{
  "schema": 1,
  "minPages": 2,
  "maxPages": 8,
  "paper": "a4",
  "minImageDpi": 300,
  "pdfStandard": "a-2b",
  "maxCharacters": 12000,
  "abstractHeading": "Abstract",
  "maxAbstractCharacters": 600,
  "requiredHeadings": ["Methods", "Results"],
  "forbidUnusedReferences": true,
  "forbiddenTerms": ["Example University"]
}
```

```powershell
vez refs report.typ --duplicates --json
vez refs report.typ --context --json
vez check report.typ --profile journal --strict --json
```

設定はプロジェクト内の通常ファイルに限り、上限は 64 KiB です。`conditions.profile` には相対パスと SHA-256 を記録します。用紙は `a4`、`a5`、`b5`（ISO）、`letter` に対応します。向きは問いません。ページの検査には組版と PDF ワーカーが必要で、省略した場合は `coverage.profile` が `unverifiable` になります。

`profileCounts` は静的な本文の空白を除いた Unicode 文字数です。見出し、数式、コード、動的に生成した文字列は含みません。要旨は既定で Abstract、要旨、概要の見出しから同階層以上の次の見出しまでです。禁止語は原稿内の文字列やコード例でも完全一致を調べます。組版結果の匿名性や投稿規定への適合は、最後に人が確認してください。

<a id="limits"></a>
## 結果を読むときの注意

- `refs` と `outline` は文字列で指定した `include` と `import` をたどります。同じファイルは1回だけ読みます。関数が生成した見出しや引用、動的なパスは取りこぼすことがあります。`refs` は `@key`、`#cite(<key>)`、`#cite(label("a/b"))` のようにキーを直接書いた引用を認識します。未使用の判定だけで文献を削除しないでください。
- 原稿の走査は合計32 MiB未満、最大1,500ファイル、見出しは最大20,000件です。文献ファイルの合計は32 MiBまでです。
- `stats` はページごとに先頭10万文字までの PDF テキストを読み取ります。ページ番号や文献も含みます。日本語の単語を分かち書きしないため、分量の目安には `characters` を使ってください。
- `--layout` の検査対象は各ページの先頭6万文字と最大5万個の描画要素です。数式や装飾が重なりとして検出されることがあります。組版は120秒、エディタへの依頼は60秒でタイムアウトします。
