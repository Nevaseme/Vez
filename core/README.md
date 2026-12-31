# Vez Core と独立 CLI

メインの Typst 原稿を指定すると、章・引用位置・依存ファイルと組版診断を一つの報告にまとめます。Zed への接続、常駐サーバー、Python、.NET は不要です。Windows 版 0.3.13 以降も同じ Rust 製 CLI を使います。

## 配布候補の使い方

[Portable Rust tests](https://github.com/Nevaseme/Vez/actions/workflows/portable.yml) の `vez-cli-OS-CPU` には、検証に成功した環境のバイナリ、対応ソースと測定結果が入ります。エディタの正式な配布状況とは別に確認してください。

1. OS と CPU に合う `vez-cli-0.5.0-…` の ZIP または tar.gz を、新しいフォルダーへ展開します。中の `vez` と `tinymist` は一緒に置きます。管理プログラムの起動や PATH の変更は不要です。
2. 展開先で `./vez --version` を試します。原稿フォルダーで `/path/to/vez check main.typ --root . --json` のように実行します。PowerShell では `& '…\vez.exe' check main.typ --root . --json` を使えます。
3. 削除するときは展開したフォルダーを削除します。原稿や出力先の PDF は別のフォルダーに保存しておいてください。

## コマンドと必要なファイル

| コマンド | 動作 | 必要な環境 |
| --- | --- | --- |
| `refs --verify`、`fix` | 書誌だけを対象にした[明示的な外部照合と DOI 表記の修正](../docs/commands.ja.md#verification)。オンライン照合はシステムの curl が必要。`--offline-cache` で通信を停止 | 独立 CLI |
| `outline`、`refs` | 見出しと BibTeX の使用状況。動的な引用などで判断できないキーは `used: null` として `--unused` から除外 | 独立 CLI |
| `check`、`compile` | 原稿の検査、PDF 作成 | 独立 CLI と Tinymist。`check --source-only` は組版不要 |
| `inspect`、`render`、`stats`、`check --layout` | PDF のしおり、ページ数、文字数・語数、レイアウト候補を取得し、指定ページを PNG に書き出す | デスクトップ版の PDF ワーカーと PDFium。`stats` と `check` は Tinymist も使用 |
| `open`、`preview` | 指定したパスを開く、または指定した Typst 原稿をプレビューする | 試験用デスクトップ版のエディタと専用プロファイル |

`vez capabilities --json` で使用できるコマンドと同梱ツールを確認します。`check --json` は Zed と共通の `manuscript/4` 報告です。`--layout` と `--compare` は併用でき、Zed でも同じレイアウト検査を繰り返します。`stats` と `check` は一時領域だけで組版します。独立版には PDF ワーカーとエディタは入っていません。文献の検査と投稿規定の使い方は[コマンド一覧](../docs/commands.ja.md#automation)を参照してください。

`@local` と `@preview` のバージョン指定に対しては、標準の Typst パッケージ格納先をデータ、キャッシュの順に探索します。`--package-path DIR`、`--package-cache-path DIR` で個別に置き換えられます。依存先を含めて一時領域へ複製し、各パッケージのツリーの SHA-256 を `conditions.packageDigests` に記録します。未取得、動的インポート、リンクや破損がある場合は `VEZ_PACKAGE_UNAVAILABLE` と終了コード 3 を返し、組版しません。検査時に暗黙のダウンロードは行いません。指定する Tinymist 自体は信頼できるものに限ってください。

## ビルドと実行

Rust 2024 対応の Cargo でリポジトリのルートからビルドします。組版には [検証に使う Tinymist](../builder/tinymist.json) を実行ファイルと同じディレクトリに置くか、`--tinymist` で指定します。Windows では実行ファイルに `.exe` が付きます。

```sh
cargo build --release --locked --manifest-path core/Cargo.toml
core/target/release/vez check main.typ --root . --source-only
core/target/release/vez check main.typ --root . --json > report.json
core/target/release/vez compile main.typ --root . -o manuscript.pdf
```

- `--root` を省略するとメイン原稿の親ディレクトリを使います。Zed でフォルダーを開いた場合は、そのフォルダーを指定します。
- `--input group=A`、`--font-path fonts`、`--ignore-system-fonts` を Zed の Tinymist 設定に合わせます。入力名ごと、フォントディレクトリごとに指定できます。相対フォントパスの起点はプロジェクトです。
- `check` は一時領域で組版します。`--layout --render-issues DIR` を指定すると、警告のあるページの PNG を出力します。`--source-only` は組版を行いません。`compile` は終了コードが 0 で、原稿と依存ファイルの再照合に通った場合だけ、指定した PDF を置き換えます。原稿の依存ファイルを出力先には指定できません。
- JSON は UTF-8 で保存します。入力変数、指定したフォントのパス、診断中の原文を含むので、共有前に内容を確認してください。

## Zed から開く

信頼済みプロジェクトで同じメイン原稿を開き、コマンドパレットから `vez: open manuscript report` を実行し、JSON を選びます。現在の原稿を同じ Core で再検査し、報告と一致した場合だけ一覧を表示します。報告に書かれた実行ファイルや移動先をそのまま使用することはありません。

`vez: check manuscript` では未保存の章も含めて検査できます。先頭行を選ぶと条件と件数を確認でき、診断、引用、見出しから原稿へ移動できます。検査中に対象のファイルや設定を変えた場合は、もう一度検査してください。

## 報告の読み方

| 項目 | 内容 |
| --- | --- |
| `schema`、`rules`、`revision` | 形式、検査規則、対象ファイルと条件から作った版の識別子 |
| `main`、`files`、`dirty` | プロジェクト内の相対パス、ファイルごとの SHA-256 と未保存状態 |
| `conditions` | ルート、フォント探索条件、入力変数、パッケージ指定、Tinymist の版 |
| `headings`、`citations`、`labels`、`references` | 静的な位置。`cite` は明示的な引用、`ref` は参照候補。既知の本文ラベルを指すものは引用から分離 |
| `diagnostics` | 発生元、重大度、文言、取得できた位置。Vez の診断にはコード、Tinymist の診断には補足を含む原文を付ける |
| `success`、`coverage`、`unresolved` | 組版の成否。未実行なら `null`。項目ごとに検査済み、未実行、検証不能を区別し、静的に追跡できない参照の位置を記録 |

`line`、`column` は 1 始まり。列は Unicode スカラー値で数えます。`start` と `end` がある場合は、先頭の BOM を除いた UTF-8 バイト位置で終端を含みません。改行コードは元のままです。

終了コード 0 は指定した検査の完了、1 はエラー検出、2 は引数や実行環境の問題、3 は検査範囲に未解決の項目がある状態です。提出可否や引用の裏付けを判定する機能は含みません。

## 引用と測定値を再検査する例

メイン原稿が `main.typ` の場合、隣に `main.vez.json` を置きます。原稿の値を `#box[数値]` で囲み、その直後に一意のラベルを置きます。引用は同じ行に書きます。

```typst
反応速度は #box[3] <rate> 倍 #cite(label("a/b"))

測定値は #box[2] <measured>
```

文献キー `a/b` に対応する PDF を著者が確認し、該当ページの一節と比較する数値を登録します。PDF と CSV はプロジェクトのルートからの相対パスです。行と列は 1 から数え、見出し行も含みます。

```json
{
  "schema": 1,
  "checks": [
    {
      "id": "speed", "anchor": "rate", "cite": "a/b",
      "pdf": "source.pdf", "page": 1, "quote": "Control group: 1.3 times.",
      "value": "1.3", "sha256": ""
    },
    {
      "id": "result", "anchor": "measured",
      "csv": "measurements.csv", "row": 3, "column": 2
    }
  ]
}
```

1. `vez check main.typ --source-only --json` で `files["source.pdf"].sha256` を確認します。原典を開いて抜粋と版を確かめたら、この値を上記の空欄へ入れます。空欄のままなら未確認です。
2. `vez check main.typ --json > before.json` で保存します。Zed の `vez: open manuscript report` で開き、候補、原稿の行、原典のページや測定表のセルを確認します。
3. 著者が原稿を修正して保存し、`vez check main.typ --compare before.json --json > after.json` を実行します。Zed では `vez: compare manuscript report` で `before.json` を選びます。過去の報告は比較専用です。移動には現在の位置を使います。

`findings` の `candidate` は数値の不一致、`consistent` は登録した値との一致、`unverifiable` は検証不能です。抜粋は著者が登録した内容です。同梱の PDF ワーカーがある場合は指定ページのテキスト層から抜粋を探し、`evidence.quoteStatus` に結果を記録します。文意の判断や単位の換算は行いません。ラベル、資料、数値が欠けた場合や PDF が変わった場合は理由を返します。

`comparison` では `resolved`（解決）、`new`（新規）、`continuing`（継続）、`recheck`（再確認）、`removed`（登録削除）、`unchanged`（変化なし）を区別します。比較用の ID は半角英数字で始め、英数字と `._:-` を使って128文字以内で付けます。登録はスキーマ 1 で 128 件、スキーマ 2 で 512 件までです。数値の確認候補は組版エラーに含めません。

### ラベルを付けずに検査する

スキーマ 2 では、`file` と `claim` に対象の章と一意な抜粋を指定できます。改行とインデントだけで折り返した本文は、空白 1 文字でつなぎます。空行、コメント、条件分岐を越えて照合することはありません。数値が複数ある場合は、抜粋に一度だけ現れる表記を `observed` に指定します。

```json
{
  "schema": 2,
  "checks": [
    {"id":"rate","file":"results.typ","claim":"The rate rose from 65% to 84%.","observed":"84%","csv":"data.csv","row":2,"column":2},
    {"id":"results","table":"results-table","csv":"data.csv","headerRows":1}
  ]
}
```

`table` は `#table(...) <results-table>` または `#figure(table(...)) <results-table>` のラベルです。CSV と同じ行数・列数を持つ静的な表の数値を照合します。`headerRows` は両方で読み飛ばす先頭行数です。表ごとに 1 件の結果を返し、`mismatchCount` と最初に違ったセルの位置・値を記録します。動的なセルや結合セルは検証不能になります。

数値を含まない抜粋には `"kind":"qualitative"` と `file`、`claim`、`cite`、`pdf`、`page`、`quote`、`sha256` を使用します。同じ段落の引用と原典 PDF の抜粋が両方見つかっても、その抜粋が主張を裏付けているかは著者が判断してください。`vez evidence main.typ --key survey --query "control group" --json` でローカルの原典を検索できます。

### 研究結果の再計算

入力付きで計算結果を挿入すると、`//|` 行のデータを改行 LF でつないだ SHA-256 を `dataSha256` として保存します。元のデータを手で変更した場合は `VEZ_STALE_RESEARCH_OUTPUT` が出ます。

外部ファイルを使った図表には `outputs` を指定します。`checks` は省略できます。下記の 0 の列は、計算時の入力ファイルの SHA-256 に置き換えます。

```json
{"schema":2,"outputs":[{"id":"fit","artifact":"figures/fit.svg","sources":{"data/raw.csv":"0000000000000000000000000000000000000000000000000000000000000000"}}]}
```

出力の欠落や元データの変更を警告し、`--strict` では終了コード 1 を返します。計算は自動実行しません。

## 検査範囲と検証

- リテラルで指定したファイルをプロジェクト内で追跡します。構文から実行時の条件分岐、別名経由の呼び出し、生成された参照のすべてを解決することはできません。認識した動的なファイル参照がある場合、組版は検証不能とします。明示したフォントディレクトリではフォントファイルの内容も照合します。システム内の全フォントのバイナリ一致は保証しません。
- 原稿は合計 32 MiB、資料は合計 512 MiB、追跡対象は 1,500 ファイルまでです。Zed で開ける報告は 16 MiB までです。
- `VEZ_TEST_TINYMIST` に実行ファイルの絶対パスを設定し、`cargo test --locked --manifest-path core/Cargo.toml -- --include-ignored` で実エンジンを含む試験を実行します。合成原稿と原典 PDF はテスト用の一時ディレクトリに生成されます。
- `python tests/paper_bench.py --vez core/target/release/vez --tinymist /path/to/tinymist` で 12・40 ページの検査を測定できます。
