# Vez の macOS・Linux 版を試す

対象は macOS の Apple Silicon・Intel と Linux x86_64 です。CI の各ジョブとアーカイブの `BUILD.json` でビルド環境を確認してください。開発者向けの検証には合成原稿だけを使います。

## 配布候補を検証する

`Portable Rust tests` の desktop ジョブは、展開後の起動試験に成功すると `vez-desktop-candidate-<OS>-<CPU>` を保存します。一般公開前の候補です。パッケージと同名の `.sha256`、エディタ・依存ライブラリ・Vez の対応ソース、ソース用の `SOURCE-SHA256SUMS` も収録します。

| 環境 | パッケージ | 同梱 CLI | ユーザー領域 |
|---|---|---|---|
| macOS | `Vez-macos-arm64` または `Vez-macos-x86_64` の `.dmg` と `.tar.gz` | `Vez.app/Contents/MacOS/vez` | `~/Library/Application Support/Vez` |
| Linux | `Vez-linux-x86_64.tar.gz` | `Vez/bin/vez` | `$XDG_DATA_HOME/vez` と `$XDG_CONFIG_HOME/vez`。未指定時は `~/.local/share/vez` と `~/.config/vez` |

1. macOS では `shasum -a 256 -c Vez-macos-arm64.dmg.sha256` などで対象ファイルを照合します。CI のアドホック署名はビルド試験専用です。Developer ID 署名・公証が済むまではビルド環境で確認し、OS の保護は解除しないでください。
2. Linux では `sha256sum -c Vez-linux-x86_64.tar.gz.sha256` で照合してから展開します。`Vez/bin/zed` で起動できます。メニューに登録する場合は置き場所を決めた後で `./Vez/register-desktop.sh` を一般ユーザーで実行します。移動した場合は再登録してください。登録を解除する場合は、アプリを削除する前に同じ場所で `./Vez/register-desktop.sh --uninstall` を実行します。この操作では利用者の設定や原稿を保持します。別の配置先を指す項目、編集済みの項目、シンボリックリンクの削除は拒否します。
3. 上表の CLI で `capabilities --json` を実行し、desktop、pdf、tinymist が有効なことを確認します。初回のエディタ起動で設定・キー割り当て・Typst 拡張をユーザー領域に用意します。既存設定は保持します。日本語のパスを含む原稿で `open` と `preview` を試し、実機で日本語入力、保存前のプレビュー、PDF 出力、通常の Zed との同時起動を確認します。
4. 更新確認は GitHub Releases の保護済み正式版を参照します。対象 OS・CPU の新しい版が公開され、ダウンロードを選ぶと、サイズと SHA-256 の確認後にダウンロードフォルダーへ保存します。同名ファイルは上書きしません。終了後に手動でアプリを入れ替えます。Windows では管理プログラムが更新と復元を担当します。

## 分離した試用版を起動する

以下は開発者がローカルで作成する `vez-desktop-trial-*.tar.gz` の手順です。再配布や既存の Zed への上書きは行いません。

1. OS と CPU に合う `vez-desktop-trial-*.tar.gz` を、自分だけが書き込める空のフォルダーに展開します。展開先は初回起動後も書き込み可能にしておきます。
2. ターミナルで展開したフォルダーに入り、一般ユーザーで `./vez example.typ` を実行します。起動用の `./vez` は POSIX シェルで動きます。内部の `app/zed` や `app/cli` は直接起動しないでください。
3. F8 でプレビューを開きます。数式の値を変えて保存前の追従を確認し、PDF に書き出した結果と見比べます。コマンドパレットの `vez: check manuscript` で原稿検査も試せます。検証には合成した原稿だけを使います。

Linux ではディスプレイ、GPU ドライバー、ビルド環境と互換性のあるシステムライブラリが必要です。

起動用スクリプトは展開先の `profile` を `--user-data-dir` で指定し、HOME と XDG の設定・データ・キャッシュ・状態の各パスを試用環境に向けます。通常の Zed の設定や拡張は移行しません。内蔵ターミナルも試用環境を引き継ぎます。OS の認証情報やネットワークを遮断する仕組みはありません。ログインと個人のプロジェクトの読み込みは避けてください。終了後は必要な原稿を別の場所に保存してから展開先を削除します。

## 分離した試用版の CLI を試す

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

配布候補の生成にはワークフローと同じ手順で `cargo tree` の結果を `.build/dependencies.txt` に保存し、`builder/sources.py --version <Zedの版> --target <ホストのトリプル>` と `builder/cli_notices.py --out "$RUNNER_TEMP/cli-notices.zip"` を実行します。上の `desktop_trial.py` に `--desktop-out out/candidate --cli-notices "$RUNNER_TEMP/cli-notices.zip"` を追加してください。macOS では `--sign-identity` にビルド環境の署名 ID を指定できます。公証は別途必要です。

作成後はこの作業用の一時フォルダーを片付けます。`--pdfium` で取得済みアーカイブを指定する場合も、対象ごとの SHA-256 を照合します。Tinymist は `tests/portable/tinymist.py` で固定アーカイブを検証し、試用版作成時に実行ファイルの版を確認します。

パッケージを別の場所へ展開し、エディタのシステム情報出力、Vez のアクション登録、同梱の Zed CLI のヘルプを確認します。次に同梱の Rust 版 CLI で合成原稿に対する `check`、`compile`、`outline`、`refs`、`inspect --layout`、`stats` の結果を JSON で検査し、出力した PDF をワーカーで描画して文字情報も確認します。`open` と `preview`、ウィンドウの表示、入力、LSP 起動、F8 の追従、既存 Zed と同時起動した場合の挙動は実機での確認が必要です。

## 内容と配布前の残作業

- Zed の release ビルドにはフォント、テーマ、画像などが埋め込まれます。エディタ、Zed の CLI、Vez の Rust 版 CLI、PDF ワーカー、PDFium を `app` に、Tinymist を `runtime` に置きます。
- Typst 拡張 0.2.2 と文法、索引、F8 の割り当てを試用プロファイルに同梱します。Windows の管理プログラムと補助ツール、リモートサーバー、システム登録、自動更新、研究用 Python 環境は含みません。
- Vez は Zed をベースとする独立した改変版です。Zed 本体、同梱フォント、Tinymist、Typst 拡張と文法、RaTeX、[PDFium chromium/8230](https://github.com/bblanchon/pdfium-binaries/releases/tag/chromium/8230) のライセンス資料を収録します。`BUILD.json` に両リポジトリのコミットと主要な実行ファイルのハッシュ、`licenses/Cargo.lock` に解決後の依存関係を記録します。
- 公開前には各 OS で対応ソースと通知の内容、実機での操作、署名・公証、更新・削除を確認します。CI の配布候補は自動で GitHub Releases に公開されません。
