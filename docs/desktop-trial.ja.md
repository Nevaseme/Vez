# Vez の macOS・Linux 版を試す

開発者向けの非公開検証用です。正式配布、再配布、既存の Zed への上書きは行いません。対象は macOS の Apple Silicon・Intel と Linux x86_64 です。実際に作成・検証した環境は CI の各ジョブとアーカイブの `BUILD.json` で確認してください。

## 起動する

1. OS と CPU に合う `vez-desktop-trial-*.tar.gz` を、自分だけが書き込める空のフォルダーに展開します。展開先は初回起動後も書き込み可能にしておきます。
2. ターミナルで展開したフォルダーに入り、一般ユーザーで `./vez example.typ` を実行します。起動用の `./vez` は POSIX シェルで動きます。内部の `app/zed` や `app/cli` は直接起動しないでください。
3. F8 でプレビューを開きます。数式の値を変えて保存前の追従を確認し、PDF に書き出した結果と見比べます。コマンドパレットの `vez: check manuscript` で原稿検査も試せます。検証には合成した原稿だけを使います。

macOS の署名・公証済みアプリ化は未完了です。OS が起動を拒否した場合は保護を解除せず、ビルド環境で確認してください。Linux ではディスプレイ、GPU ドライバー、ビルド環境と互換性のあるシステムライブラリが必要です。

起動用スクリプトは展開先の `profile` を `--user-data-dir` で指定し、HOME と XDG の設定・データ・キャッシュ・状態の各パスを試用環境に向けます。通常の Zed の設定や拡張は移行しません。内蔵ターミナルも試用環境を引き継ぎます。OS の認証情報やネットワークを遮断する仕組みはありません。ログインと個人のプロジェクトの読み込みは避けてください。終了後は必要な原稿を別の場所に保存してから展開先を削除します。

## 同梱 CLI を試す

エディタは `./vez`、原稿を操作する Rust 版 CLI は `./app/vez` から起動します。次の例は展開先で実行します。別の原稿を試す場合はメイン原稿のパスと `--root` を合わせてください。引用の使用状況は `./app/vez refs main.typ --root . --json` で BibTeX 文献を参照する原稿に対して調べます。

```sh
./app/vez check example.typ --root . --ignore-system-fonts --json
./app/vez compile example.typ --root . --ignore-system-fonts -o example.pdf --json
./app/vez outline example.typ --root . --json
./app/vez inspect example.pdf --layout --json
./app/vez stats example.typ --root . --ignore-system-fonts --json
```

## 作成と検証

リポジトリのルートで `.github/workflows/portable.yml` の desktop ジョブと同じパッチ適用と release ビルドを済ませます。Python 3.12 以降で次を実行します。Tinymist、Typst 拡張、PDFium の取得には通信が必要です。

```sh
python3 tests/test_desktop_trial.py
cargo build --locked --release --manifest-path core/Cargo.toml
export RUNNER_TEMP="$(mktemp -d)"
python3 tests/portable/tinymist.py
curl -fLsS --retry 3 https://api.zed.dev/extensions/typst/0.2.2/download -o "$RUNNER_TEMP/typst.tar.gz"
python3 builder/desktop_trial.py --zed .build/zed --cli core/target/release/vez \
  --tinymist "$RUNNER_TEMP/tinymist" --typst "$RUNNER_TEMP/typst.tar.gz" --out out/desktop
```

作成後はこの作業用の一時フォルダーを片付けます。`--pdfium` で取得済みアーカイブを指定する場合も、対象ごとの SHA-256 を照合します。Tinymist は `tests/portable/tinymist.py` で固定アーカイブを検証し、試用版作成時に実行ファイルの版を確認します。

パッケージを別の場所へ展開し、エディタのシステム情報出力、Vez のアクション登録、同梱の Zed CLI のヘルプを確認します。次に同梱の Rust 版 CLI で合成原稿に対する `check`、`compile`、`outline`、`refs`、`inspect --layout`、`stats` の結果を JSON で検査し、出力した PDF をワーカーで描画して文字情報も確認します。`open` と `preview`、ウィンドウの表示、入力、LSP 起動、F8 の追従、既存 Zed と同時起動した場合の挙動は実機での確認が必要です。

## 内容と配布前の残作業

- Zed の release ビルドにはフォント、テーマ、画像などが埋め込まれます。エディタ、Zed の CLI、Vez の Rust 版 CLI、PDF ワーカー、PDFium を `app` に、Tinymist を `runtime` に置きます。
- Typst 拡張 0.2.2 と文法、索引、F8 の割り当てを試用プロファイルに同梱します。Windows の管理プログラムと補助ツール、リモートサーバー、システム登録、自動更新、研究用 Python 環境は含みません。
- Vez は Zed をベースとする独立した改変版です。Zed 本体、同梱フォント、Tinymist、Typst 拡張と文法、RaTeX、[PDFium chromium/8230](https://github.com/bblanchon/pdfium-binaries/releases/tag/chromium/8230) のライセンス資料を収録します。`BUILD.json` に両リポジトリのコミットと主要な実行ファイルのハッシュ、`licenses/Cargo.lock` に解決後の依存関係を記録します。
- 公開前には、Windows 用の `builder/sources.py` 相当の対応ソース一式、Git・レジストリ依存ソースと第三者通知の収集・照合、各 OS の実機試験、署名・更新・削除方法の確認が必要です。公開リポジトリのダウンロード可能な成果物としては扱いません。
