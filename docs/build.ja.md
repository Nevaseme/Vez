# ビルド手順

[README](../README.ja.md) ・ [English](build.md)

Windows x64、PowerShell 7、Git、Python 3.11 以降、Rustup、Visual Studio の C++ ツールと Spectre 対策ライブラリ、Windows SDK、.NET Framework 4.8 を用意します。

Windows 版の Setup と更新プログラムには .NET Framework が必要です。執筆・閲覧ツールはエディタと同梱の PDF ワーカーで動作します。

Windows の `bin/vez.exe` は Rust 製です。起動するたびにインストール先と選択中の版を確認し、0.3.13 以降の CLI を直接起動します。古い版への切り替えに備え、管理プログラムには旧 CLI の呼び出し処理が残ります。既存のランチャーは `console.json` に記録されたパスとハッシュが一致する場合だけ移行します。

`cargo test --locked --manifest-path manager/Cargo.toml` で選択処理を検査できます。`./tests/Tools.ps1` は試験専用の一時領域でロールバック、設定の分離、引数とエラー応答を確認します。

## ローカルでの確認

リポジトリのルートから、変更した箇所に合わせて実行します。

```powershell
./tests/Preview.ps1
./builder/Build-Manager.ps1 -Test
./tests/Tools.ps1
python tests/test_core.py
python tests/test_buttons.py
python tests/test_manual.py
```

コマンドや設定を追加したら、日英両方の表に行を追加します。`python tests/manual.py --write` でCLI の引数・オプション、パレット名、キー割り当て、型、初期値、選択肢を更新できます。使い方や条件は最後の列に記入します。

Zed をビルドせずに表、数式、画像、PDF 通信とワーカーを確認するには、`cargo test --locked --workspace --all-features --manifest-path adapters/Cargo.toml` を実行します。[エディタからの利用方法](../adapters/README.md) に、編集範囲の扱いと PDFium の配置をまとめています。

## 配布版のビルド

[リリース](https://github.com/Nevaseme/Vez/releases)から `BUILD.json` を取得し、リポジトリのルートに置きます。パッケージ化にはリリースタグの版を使います。エディタを再利用した版では、`builderCommit` の版でエディタをビルドし、`out/core` をリリースタグの作業フォルダーにコピーします。

```powershell
$b = Get-Content ./BUILD.json -Raw | ConvertFrom-Json
./builder/Build-Editor.ps1 -Version $b.version -Commit $b.commit
./builder/Package.ps1 -Tag $b.tag -Builder $b.builderCommit
python builder/core.py check-package
./tests/Tools.ps1
./tests/Install.ps1 -PreviewClicks
```

- `python tests/test_buttons.py` は、Vez が追加した GPUI のボタンとチェックボックスの定義、イベント処理、更新操作の呼び出し先、執筆ツールの画面一覧を照合します。ボタンを増やしたらこの一覧と操作試験を更新してください。
- `./tests/Tools.ps1` はSetup のボタンと CLI を検査します。ファイルの選択、クリップボード、インストール先の変更にはテスト用の処理を使います。
- `./tests/Install.ps1 -PreviewClicks` は配布版のプレビュー、PDF、設定、更新画面を操作します。更新プログラムは、渡された引数を記録するテスト用プログラムに置き換えます。更新や復元の確認画面で取り消した後に処理が始まると失敗します。

特定の画面だけを再テストするには、別の PowerShell プロセスで `pwsh -NoProfile -File ./tests/PreviewClicks.ps1 -Slot <バージョンのフォルダー> -Only Reader` を実行します。`-Slot` には `app` と `runtime` を含むフォルダー、`-Only` には `Tools`、`Reader`、`Preview`、`Settings`、`Updates`、`Reports`、`Session` のいずれかを指定します。外部サイトを開くボタンなどはコードの検査のみです。

`-Only Cover` は本文の3ページ目から表紙の題名、日付、名前付きの欄などに戻り、丸の表示位置と原稿が変わっていないことを確認します。

初回実行時は [Rust 製の試験プログラム](../tests/desktop/Cargo.toml) をビルドします。このプログラムは一時プロファイルを使うエディタを非表示のデスクトップで起動し、Windows UI Automation で画面の構成を取得します。試験が終わると専用のジョブを閉じて子プロセスを終了します。Windows に対話型デスクトップがない場合は、エディタのクリック試験だけをスキップし、ログに警告を残します。

出力先は `out/release` です。Setup と更新プログラムだけをビルドする場合は `./builder/Build-Manager.ps1` を実行します。旧版から更新できるように、更新プログラムのファイル名は `Zed-Typst-Manager.exe` のままにしてください。

## 配布

Vez の製品版は [manager/Cargo.toml](../manager/Cargo.toml) の `package.version` で指定します。変更後は同じクレートの `Cargo.lock` も更新してください。Windows の配布処理では Setup と管理プログラムの PE 版情報を照合し、更新用の版番号には先頭に世代番号を付けます。タグには Zed 本体のバージョンとビルドの実行 ID を使います。旧版は更新時に URL とファイル名を照合するため、リポジトリの URL と旧版向けの配布ファイル名は維持します。

[Build editor](../.github/workflows/build.yml) はプッシュ時、定期実行時、手動実行時に Zed の安定版を確認します。[変更されたファイル](../builder/core.py)に応じて、本体のビルド、再パッケージ、公開のスキップを選びます。手動実行で `force` を指定するとコンパイラのキャッシュを使いません。

[移植性の検証](../.github/workflows/portable.yml)では Windows、Linux、macOS で共通処理をテストします。Linux と macOS では Zed 本体、CLI、PDF 描画プロセスもビルドします。展開した[試験用パッケージ](desktop-trial.ja.md)で起動情報、アクション一覧、CLI の6コマンド、PDF 描画を確認します。続いて読み取り専用の配置で同梱 CLI の検出、初回プロファイル作成、既存設定の保持を検証します。対応ソースと SHA-256 を添えて、Linux x86_64 の tar.gz、macOS の Apple Silicon・Intel 向けアプリの tar.gz と DMG を `vez-desktop-candidate-*` に保存します。実機での画面操作、Developer ID 署名・公証、正式公開は別途行います。

変更したファイルと試験の対応は [portable_ci.py](../builder/portable_ci.py) で管理します。手動実行は全試験が対象です。`cold` を選ぶとキャッシュを読み書きしません。通常は Windows 本体の sccache に加え、3 OS で構文解析用 Git オブジェクト、共通テストと独立 CLI の依存ライブラリを再利用します。macOS・Linux 本体は OS、CPU、Rust と上流の Cargo.lock ごとに初回のローカル sccache を各 896 MiB まで保存します。再利用時はローカルの余裕を 5 GiB に広げ、同じキーには再保存しません。

効果の確認には同じ版を `cold` と通常設定で実行し、同じ上流コミットであることを確認してください。ジョブ全体の時間と概要欄の Cargo 所要時間・ヒット数を比較します。キャッシュの保存と復元も時間に含め、ジョブの省略は別に集計します。

ビルドは [Git パッチ](../patches) を新しい Zed のチェックアウトに適用します。通常の適用に失敗すると、元のファイルと上流の変更を使って 3 方向マージを試みます。競合が残ればビルドを中止します。パッチが適用できても、上流の型や API に変更があれば Rust 側の修正が必要です。

macOS・Linux の検証用ビルドで執筆ツールを試す場合は、次の点に注意してください。

- PDFium は `vez-pdf` と同じディレクトリに置きます。Tinymist は配布候補ではほかの実行ファイルと同じ Linux の `Vez/bin` または macOS の `Vez.app/Contents/MacOS` に、分離した試用版では `app` から見て `../runtime/tinymist` に置きます。
- 表の編集、文献の検索、辞書にある物質名や SMILES の挿入、校正、LaTeX 数式の変換、レビュー、ノート、ZIP 作成は Python を使いません。スペルチェックは macOS・Linux では Hunspell と対象言語の辞書、Windows では OS の辞書を使います。追加の研究ツールには通常版の CPython 3.12～3.14 が必要です。
- 研究用ライブラリは執筆ツールで選んでから取得します。`python3 -I -B tests/portable_research.py` は一時ディレクトリにテスト用ライブラリを取得し、各ツールの実行と削除を確認します。通信が発生します。

Tinymist のバージョンと各配布ファイルの SHA-256 は [tinymist.json](../builder/tinymist.json) にまとめています。更新時は [依存関係の表記](../licenses/DEPENDENCIES-NOTICE.txt) も合わせてください。

[Publish Windows release](../.github/workflows/publish.yml) は配布物を検証し、インストール、更新、復旧をテストしてから公開します。手動で `build_id` を指定すると、保存期限内の成功したビルドを再利用できます。

エディタの変更、Setup、更新プログラムは [GPL-3.0-or-later](../LICENSE) です。各リリースには `editor-sources.zip` と `dependency-sources.zip` が付属します。[Setup と更新プログラム](../manager)、[ビルドスクリプト](../builder) は対応するタグに、第三者のライセンスは配布パッケージの `licenses/` にあります。

[独立 CLI と原稿検査](../core/README.md) のテストは、`VEZ_TEST_TINYMIST` に Tinymist の絶対パスを設定して `cargo test --locked --manifest-path core/Cargo.toml -- --include-ignored` を実行します。エディタで未保存原稿の検査と章への移動を試す場合は、クリック試験を `-Only Manuscript` で実行します。CLI 報告を開いて引用と測定結果を修正し、再検査する試験は `-Only Evidence -Cli <独立版の vez.exe>` です。[試験結果と未確認項目](inspection-tests.ja.md) に確認範囲と所要時間を記録しています。
