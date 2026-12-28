# Zed Typst

[English](README.md)

[Typst](https://typst.app) のライブプレビューを組み込んだ Windows 版 [Zed](https://zed.dev) です。プレビューの文字をクリックすると、原稿の該当箇所に戻れます。

**[Windows x64 版をダウンロード](https://github.com/Nevaseme/zed-typst/releases/latest/download/Zed-Typst-Setup.exe)** ・ [使い方](docs/guide.ja.md) ・ [リリース](https://github.com/Nevaseme/zed-typst/releases)

![左側に Typst 原稿、右側に数式と表のプレビューを表示した画面](docs/preview.png)

## 使い始める

1. `Zed-Typst-Setup.exe` を開き、左下の **日本語** を押します。Zed と Tinymist を先にインストールする必要はありません。
2. 公式 Zed を残すなら **別のエディタとして追加する** を選びます。今のショートカットと設定を引き継ぐなら、Zed を閉じて **今の Zed を置き換える** を選びます。
3. `.typ` ファイルを開いて **F8** を押すと、右側にプレビューが開きます。入力した内容は保存前でも反映されます。[画面のサンプル原稿](manager/example.typ)

Markdown でも **F8** で LaTeX 記法の数式をプレビューできます。

更新は **☰ → Check for Updates** または **Help → Check for Updates** で確認できます。[公式 Zed に戻す](docs/guide.ja.md#公式-zed-に戻す)には、設定（**Ctrl+,**）で **Zed Typst** を開きます。

[ビルド手順](docs/build.ja.md) ・ [GPL-3.0-or-later](LICENSE)
