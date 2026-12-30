# Vez

[English](README.md)

Vez は [Zed](https://zed.dev) をベースにした Windows 向けエディタです。[Typst](https://typst.app) の原稿と組版結果を並べて編集できます。プレビューの文字をクリックすると、原稿の該当箇所に戻れます。

**[Windows x64 版をダウンロード](https://github.com/Nevaseme/Vez/releases/latest)**

[基本操作](docs/guide.ja.md) ・ [機能ガイド](docs/features.ja.md) ・ [エディタの操作一覧](docs/actions.ja.md) ・ [コマンドライン](docs/commands.ja.md) ・ [設定一覧](docs/settings.ja.md)

![左側に Typst 原稿、右側に数式と表のプレビューを表示した画面](docs/preview.png)

## 使い始める

1. `Vez-Setup.exe` を開き、左下の **日本語** を押します。Zed と Tinymist を先にインストールする必要はありません。
2. 公式 Zed を残すなら **別のエディタとして追加する** を選びます。今のショートカットと設定を引き継ぐなら、Zed を閉じて **今の Zed を置き換える** を選びます。
3. `.typ` ファイルを開いて **F8** を押すと、右側にプレビューが開きます。入力した内容は保存前でも反映されます。[画面のサンプル原稿](manager/example.typ)

Markdown でも **F8** で LaTeX 記法の数式をプレビューできます。

更新は **☰ → Check for Updates** または **Help → Check for Updates** で確認できます。[公式 Zed に戻す](docs/features.ja.md#restore)には、設定（**Ctrl+,**）で **Vez** を開きます。

<details>
<summary>インストール前に確認すること</summary>

**別のエディタとして追加する** を選ぶと、公式 Zed の実行ファイルはそのままです。**今の Zed を置き換える** を選ぶと、選択した `Zed.exe` を復元用に保存してから Vez に入れ替えます。復元時はファイルが変わっていないか確認します。

セットアップにはコード署名がありません。[リリース](https://github.com/Nevaseme/Vez/releases/latest) から `SHA256SUMS.txt` も入手し、PowerShell で `Get-FileHash .\Vez-Setup.exe -Algorithm SHA256` を実行すると、同じリリースの `Vez-Setup.exe` の値と照合できます。更新時はダウンロードしたファイルの SHA-256 を自動で確認します。ベースにした Zed の版とビルド元は `BUILD.json` にあります。

</details>

<details>
<summary>旧版からの移行</summary>

Zed Typst と Vez 0.2.0 以前からは、設定を引き継いで自動で更新できます。手動更新の場合は [0.2.1](https://github.com/Nevaseme/zed-typst/releases/latest) で再起動した後、もう一度 **Check for Updates** を選んでください。

</details>

[ビルド手順](docs/build.ja.md) ・ [GPL-3.0-or-later](LICENSE)
