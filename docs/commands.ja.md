# Vez コマンドライン

[English](commands.md) · [基本操作](guide.ja.md) · [機能ガイド](features.ja.md) · [エディタの操作一覧](actions.ja.md) · [設定一覧](settings.ja.md)

引用と測定値の根拠を検査し、Zed で報告を開く機能には、[独立 CLI](../core/README.md) を使います。このページは Windows 同梱版の手引きです。

原稿のあるフォルダーから `vez check report.typ` を実行すると、PDF を書き換えずにエラーと警告を確認できます。`--json` を付けると、AI エージェントやスクリプトが修正すべきファイルと行を読み取れます。

<a id="setup"></a>
## PowerShell で使い始める

Vez 0.2.6 以降には `bin\vez.exe` が付属します。次の2行でインストール先を調べ、今のターミナルで `vez` を使えるようにします。既定の場所から移した場合も同じです。

```powershell
$dir = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Nevaseme.ZedTypst').InstallLocation
$env:Path = "$dir\bin;$env:Path"
vez --version
vez --help
```

毎回使う場合は Windows の「環境変数」で、ユーザーの `Path` に `$dir\bin` の実際のパスを追加し、ターミナルや AI ツールを起動し直します。既定では `%LOCALAPPDATA%\Programs\Vez\bin` です。Setup は `Path` を変更しません。インストール先の直下にある `Vez.exe` はエディタの起動用です。

<a id="commands"></a>
## コマンド

`vez コマンド 引数 [オプション]` の順で実行します。引数は1つです。`SOURCE` は保存済みの `.typ`、`PDF` は `.pdf`、`PATH` は既存のファイルかフォルダーです。相対パスは現在の作業フォルダーを基準にします。空白のある名前は `"第 1 章.typ"` のように囲みます。

| コマンド | 引数 | 指定できるオプション | 用途 | 例 |
| --- | --- | --- | --- | --- |
| `open` | `PATH` | `--json` | Vez でファイルやフォルダーを開く。 | `vez open .` |
| `preview` | `SOURCE` | `--json` | 原稿を開き、F8 と同じプレビューを依頼する。 | `vez preview report.typ` |
| `compile` | `SOURCE` | `--output`, `--root`, `--input`, `--font-path`, `--ignore-system-fonts`, `--json` | 組版に成功したら PDF を作成または置換する。 | `vez compile report.typ -o draft.pdf` |
| `check` | `SOURCE` | `--root`, `--input`, `--font-path`, `--ignore-system-fonts`, `--layout`, `--json` | 組版してエラーと警告を調べる。出力用の PDF は残さない。 | `vez check report.typ --json` |
| `inspect` | `PDF` | `--layout`, `--json` | PDF のページ数としおりを読み取る。 | `vez inspect draft.pdf --layout` |
| `refs` | `SOURCE` | `--root`, `--bib`, `--unused`, `--json` | BibTeX の各文献が原稿に引用されているか調べる。 | `vez refs report.typ --unused` |
| `outline` | `SOURCE` | `--root`, `--json` | 見出しをファイル名、行番号、階層とともに列挙する。 | `vez outline report.typ` |
| `stats` | `SOURCE` | `--root`, `--input`, `--font-path`, `--ignore-system-fonts`, `--json` | 組版結果からページ数、文字数、単語数を求める。 | `vez stats report.typ --json` |

`open` と `preview` は Vez が有効なときに使えます。成功はエディタが要求を受け付けたことを示します。プレビューの描画完了や組版の成功を待つには適しません。信頼の確認が出たら原稿の出所を確認してください。

ほかの6つはエディタを起動しません。ディスクに保存した内容を使い、未保存の編集やエディタの設定は読みません。章を分けて書いている場合、論文全体を組版するファイルを指定してください。`--root` はファイルの探索範囲を指定します。

<a id="options"></a>
## オプション

値は空白で区切ります。`…` の付いたものは、オプション名から繰り返して指定できます。`vez compile --help` のように個別の使い方も確認できます。

| オプション | 短縮形 | 値 | 省略時 | 効果 |
| --- | --- | --- | --- | --- |
| `--output` | `-o` | `PDF` | 原稿と同じ場所・同じ名前の PDF | 既存フォルダーの `.pdf` を指定。成功すると確認なしで置き換える。 |
| `--root` | — | `DIR` | 原稿があるフォルダー | プロジェクトの最上位フォルダー。原稿と参照する文献ファイルをこの中に置く。 |
| `--input` | — | `KEY=VALUE` … | 追加なし | `sys.inputs` に文字列を渡す。キーは重複不可。 |
| `--font-path` | — | `DIR` … | 追加なし | フォントの検索先に既存のフォルダーを加える。 |
| `--ignore-system-fonts` | — | — | システムフォントも検索 | システムフォントの自動検索を止める。 |
| `--layout` | — | — | 検査なし | 文字の重なりやはみ出し、紙端の図表、ページ末の見出しの候補をページ別に警告。 |
| `--bib` | — | `BIB` … | `#bibliography("…bib")` から検出 | 指定した `.bib` だけを調べる。 |
| `--unused` | — | — | 全件 | 引用が見つからなかった文献だけを表示。 |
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

原稿を保存して `check` を実行します。失敗したら `diagnostics` の `file`、`line`、`column` を開き、修正後に再検査します。`--layout` の警告は該当ページを目視で確認してください。提出用 PDF を上書きしないように、例では確認用の `draft.pdf` に書き出します。

```powershell
$report = vez check report.typ --layout --json | ConvertFrom-Json
$code = $LASTEXITCODE
$report.diagnostics | Format-Table severity, file, line, column, page, message
if ($code -eq 0) {
    vez compile report.typ -o draft.pdf --json
}
```

**終了コード** は `0` が成功（警告のみを含む）、`1` が組版・ファイル・起動などの失敗、`2` が引数やオプションの誤りです。通常のテキスト出力では診断を標準エラーに送ります。

```json
{
  "command": "check",
  "ok": false,
  "file": "C:\\paper\\report.typ",
  "result": null,
  "diagnostics": [
    {
      "severity": "error",
      "message": "unknown variable: total",
      "file": "C:\\paper\\results.typ",
      "line": 12,
      "column": 6,
      "page": null
    }
  ]
}
```

一番外側の `file` は指定したファイルです。各診断の `file` はその原因があるファイルです。`severity` は `error`、`warning`、`help`、`hint` のいずれかです。行、列、PDF のページ番号は1から始まり、特定できない位置は `null` になります。列は Unicode の文字単位です。レイアウト警告は組版したページの位置を示します。

| コマンド | 成功時の `result` |
| --- | --- |
| open / preview | `requested` に依頼した操作名。 |
| compile | `output` に PDF の絶対パス。 |
| check | 通常は `null`。`--layout` を付けると `pages`。 |
| inspect | `pages` と `bookmarks` の配列。各しおりに `title` と `page`。移動先がない場合は `0`。 |
| refs | `entries` の配列。各文献に `file`、`key`、`title`、`used`。 |
| outline | `headings` の配列。各見出しに `file`、`line`、`level`、`title`。 |
| stats | `pages`、空白を除く `characters`、連続した文字・数字をまとめた `words`。 |

<a id="limits"></a>
## 結果を読むときの注意

- `refs` と `outline` は文字列で指定した `include` と `import` をたどります。同じファイルは1回だけ読みます。関数が生成した見出しや引用、動的なパスは取りこぼすことがあります。`refs` は `@key`、`#cite(<key>)`、`#cite(label("a/b"))` のようにキーを直接書いた引用を認識します。未使用の判定だけで文献を削除しないでください。
- 原稿の走査は合計32 MiB未満、最大1,500ファイル、見出しは最大20,000件です。BibTeX は1ファイル8 MiB、合計32 MiBまでです。
- `stats` はページごとに先頭10万文字までの PDF テキストを読み取ります。ページ番号や文献も含みます。日本語の単語を分かち書きしないため、分量の目安には `characters` を使ってください。
- `--layout` の検査対象は各ページの先頭6万文字と最大5万個の描画要素です。数式や装飾が重なりとして検出されることがあります。組版は120秒、エディタへの依頼は60秒でタイムアウトします。
