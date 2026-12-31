# 別のエディタから Vez の処理を使う

このディレクトリはエディタ本体や GPUI を含みません。Vez に組み込む処理と同じ [Rust ソース](../src) を直接コンパイルします。リポジトリ全体を同じコミットで取得して、ルートから実行してください。

```sh
cargo test --locked --workspace --all-features --manifest-path adapters/Cargo.toml
cargo build --locked --release --manifest-path adapters/Cargo.toml -p vez-pdf
```

| 機能 | Rust からの入口 | ホストの役割 |
| --- | --- | --- |
| 原稿検査・書誌・根拠 | [vez-core](../core/src/lib.rs) の `check`、`references`、`evidence`、`verify` | プロジェクトの範囲、未保存の原稿、検査結果の表示を管理する |
| 表・数式・図・画像 | [vez-writing](writing/lib.rs) の `table`、`formula`、`figures`、`image` | 選択範囲、クリップボード、ダイアログ、元に戻す操作を管理する |
| PDF 閲覧・検索 | [vez-pdf](../src/pdf_protocol.rs) の `Request::exchange` と同名の実行ファイル | 子プロセスの寿命、読み取り先、キャンセル、描画を管理する |

## 編集

1. 原稿のスナップショット、文書 ID、版、選択範囲を取得します。範囲は UTF-8 の先頭から数えたバイト位置で、末尾を含みません。
2. 作業スレッドで `TableEdit::prepare` を呼びます。空行・既存表の編集には `false` を指定します。`true` はユーザーが明示的に新規挿入を選んだ場合だけに使います。`None` の場合は原稿を変更しません。
3. 表を編集して `Table::source` の検証を通し、`TableEdit::replacement` で置換範囲と文字列を受け取ります。文書 ID、版、書き込み可否を再確認し、変更がなければ一回の操作で置き換えます。[実行例](writing/tests/edit.rs) は絵文字を含む選択範囲と既存表の再編集を検査します。

表計算ソフトから貼り付ける場合はホストが出所を判定します。空行を `table::blank_markup` で確認し、`table::from_sheet` が変換できなければ通常の貼り付けに戻します。画像は読み取りを許可したデータを `Photo::from_bytes` に渡し、変換結果は元の画像と別に保存します。

## 書誌・校正・レビュー

`vez-writing` の `project` 機能を有効にすると [Manuscript](writing/project.rs) を利用できます。表・数式・画像のみを使う場合は既定の構成で十分です。

```toml
[dependencies]
vez-writing = { path = "../Vez/adapters/writing", features = ["project"] }
```

ホストで選択したプロジェクトの絶対パス、編集中のファイル、必要に応じて主原稿、未保存の本文、選択範囲を `Manuscript::new` に渡します。本文と選択範囲は同じ版から取得してください。

- `corrections()` はカーソル周辺の行に対する置換候補を返します。参照ラベルの補完が必要な場合だけローカルの章をたどります。
- `references(&dirty)` には未保存ファイルの絶対パス一覧を渡します。`targets()` で候補を表示し、`entries()` で検査済みの書誌を読み込みます。`citation()` は選択したキーから引用の置換候補を作ります。
- `reviews()` で取得した版とコメントの番号を `suggestion()` に渡します。レビューの更新や引用位置のずれを検出すると、変更を拒否します。

これらの操作は原稿や書誌を直接書き換えません。ホストが版と範囲を再確認し、ユーザーの選択した候補だけを適用します。[実行例と拒否条件](writing/tests/project.rs) も参照してください。

## PDF

信頼した配布物の `vez-pdf` を絶対パスで直接起動します。実行ファイルと同じディレクトリに対象 OS・CPU に合う PDFium を置きます。プロジェクト内のファイルは [vez_core::plain](../src/paper_paths.rs) で検査します。外部の報告や書誌から得たパス、コマンド、URL をそのまま使用しないでください。

- 保存済みの PDF は `pdf-worker` とファイルの絶対パスを別々の引数として渡します。未保存の原稿ではパスの代わりに `-` を指定し、要求ごとに PDF のバイト列を送ります。
- 標準入力と標準出力をパイプにして、同時に一件だけ `Request::exchange` を呼びます。ページ番号はゼロから始まります。幅 0 はテキスト情報のみ取得します。保存済みファイルは表示行を指定して分割描画できます。
- 失敗・キャンセル時は両方のパイプを閉じ、子プロセスも破棄します。前の応答が残るプロセスを再利用しません。注釈の保存と出力検証は [pdf_save.rs](../src/pdf_save.rs)、実際の PDF を使う試験は [Live.cjs](../tests/Live.cjs) にあります。

各機能は同じリビジョンのホストとワーカーを組み合わせて使います。これらは開発用の接続口です。Winc 用プラグインや、異なるバージョン間で互換性を保証する SDK は含みません。
