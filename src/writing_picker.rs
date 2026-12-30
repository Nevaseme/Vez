// SPDX-License-Identifier: GPL-3.0-or-later
//! One native, searchable list for commands and document navigation.
use gpui::{App, Context, DismissEvent, Focusable, Task, Window};
use picker::{Picker, PickerDelegate};
use smol::channel::{Receiver, Sender};
use std::sync::Arc;
use ui::prelude::*;
use workspace::Workspace;

struct Choices {
    title: Arc<str>,
    labels: Vec<(SharedString, String)>,
    matches: Vec<usize>,
    selected: usize,
    result: Sender<Option<usize>>,
}

impl PickerDelegate for Choices {
    type ListItem = ui::ListItem;
    fn name() -> &'static str {
        "VezWritingPicker"
    }
    fn match_count(&self) -> usize {
        self.matches.len()
    }
    fn selected_index(&self) -> usize {
        self.selected
    }
    fn set_selected_index(&mut self, i: usize, _: &mut Window, _: &mut Context<Picker<Self>>) {
        self.selected = i;
    }
    fn placeholder_text(&self, _: &mut Window, _: &mut App) -> Arc<str> {
        self.title.clone()
    }
    fn update_matches(
        &mut self,
        query: String,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        let query = query.trim().to_lowercase();
        self.matches.clear();
        self.matches.extend(
            self.labels
                .iter()
                .enumerate()
                .filter_map(|(i, (_, key))| key.contains(&query).then_some(i)),
        );
        self.selected = 0;
        Task::ready(())
    }
    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Option<Self::ListItem> {
        let label = self.labels.get(*self.matches.get(ix)?)?.0.clone();
        Some(
            ui::ListItem::new(ix)
                .inset(true)
                .toggle_state(selected)
                .aria_role(gpui::Role::ListItem)
                .aria_label(label.clone())
                .child(Label::new(label)),
        )
    }
    fn confirm(&mut self, _: bool, _: &mut Window, cx: &mut Context<Picker<Self>>) {
        if let Some(&index) = self.matches.get(self.selected) {
            let _ = self.result.try_send(Some(index));
            cx.emit(DismissEvent);
        }
    }
    fn dismissed(&mut self, _: &mut Window, _: &mut Context<Picker<Self>>) {
        let _ = self.result.try_send(None);
    }
}

pub(super) fn pick(
    ws: &mut Workspace,
    win: &mut Window,
    cx: &mut Context<Workspace>,
    title: &'static str,
    labels: Vec<String>,
) -> Receiver<Option<usize>> {
    let (send, recv) = smol::channel::bounded(1);
    let list = Choices {
        title: title.into(),
        matches: (0..labels.len()).collect(),
        selected: 0,
        result: send,
        labels: labels
            .into_iter()
            .map(|s| {
                let key = s.to_lowercase();
                (s.into(), key)
            })
            .collect(),
    };
    ws.toggle_modal(win, cx, move |win, cx| Picker::uniform_list(list, win, cx));
    recv
}

pub(super) fn tools(typst: bool, ja: bool) -> (Vec<&'static str>, Vec<String>) {
    [
        ("cite", "Citations and bibliography", "引用と参考文献"),
        ("reference", "Open cited PDF", "引用した文献のPDFを開く"),
        ("spell", "Check spelling", "スペルチェック"),
        ("fix", "Fix at cursor", "カーソル位置の修正候補"),
        (
            "math",
            "Convert LaTeX math selection",
            "選択したLaTeX数式を変換",
        ),
        ("grid", "Insert or edit table", "表を挿入・編集"),
        ("paste", "Paste image as figure", "画像を図として貼り付け"),
        (
            "review",
            "Review comments and suggestions",
            "コメントと修正案を確認",
        ),
        ("recovery", "Save or recover draft", "下書きの保存・復元"),
        (
            "export",
            "Export pages or source archive",
            "ページや原稿一式を書き出す",
        ),
        (
            "present",
            "Present saved document",
            "保存した原稿で発表する",
        ),
        ("notes", "Markdown notes", "Markdownノート"),
        ("links", "Links and backlinks", "リンクと参照元"),
        ("new", "New from template", "テンプレートから作成"),
        (
            "external",
            "Preview saved LaTeX or Quarto",
            "保存したLaTeX・Quarto原稿をプレビュー",
        ),
        (
            "chemistry",
            "Chemistry (SMILES)",
            "化学構造式・反応図（SMILES）",
        ),
        ("research", "Research tools", "研究ツール"),
    ]
    .into_iter()
    .filter(|(mode, _, _)| {
        // Keep the common commands first. Do not offer an unavailable helper.
        (typst || !matches!(*mode, "chemistry" | "research"))
            && (cfg!(windows) || matches!(*mode, "cite" | "reference" | "grid" | "recovery"))
    })
    .map(|(mode, en, jp)| (mode, if ja { jp } else { en }.to_owned()))
    .unzip()
}

#[derive(Clone, Copy)]
pub(super) enum Input {
    Find,
    Folder,
    Note,
    Selector,
    Resolution,
    Caption,
    Label,
    Color,
    Merge,
    Doi,
    Zotero,
}

impl Input {
    fn label(self, ja: bool) -> &'static str {
        match (self, ja) {
            (Self::Caption, true) => "表題（空欄で削除）",
            (Self::Caption, false) => "Table caption. Leave blank to remove.",
            (Self::Label, true) => "表のラベル（例　tab-1）",
            (Self::Label, false) => "Table label, e.g. tab-1",
            (Self::Color, true) => "先頭行の色（例　#EEEEEE、空欄で解除）",
            (Self::Color, false) => "First row color, e.g. #EEEEEE. Leave blank to clear.",
            (Self::Merge, true) => "選択セルから結合する行数,列数（例　1,2）",
            (Self::Merge, false) => "Rows, columns to merge from this cell, e.g. 1,2",
            (Self::Doi, true) => "DOIまたはarXiv ID（doi.org で検索）",
            (Self::Doi, false) => "DOI or arXiv ID to look up on doi.org",
            (Self::Zotero, true) => "この端末のZoteroで著者名・タイトルを検索",
            (Self::Zotero, false) => "Find a title or author in Zotero on this computer",

            (Self::Find, true) => "見出し・ラベルを検索（空欄で絞り込みを解除）",
            (Self::Find, false) => "Find a heading or label. Leave blank to clear the filter.",
            (Self::Folder, true) => "プロジェクト内のフォルダー（例　figures/images、空欄で直下）",
            (Self::Folder, false) => {
                "Folder in this project, e.g. figures/images. Leave blank for the root."
            }
            (Self::Selector, true) => "検索するTypst要素（例　heading）",
            (Self::Selector, false) => "Typst selector, e.g. heading",
            (Self::Resolution, true) => "PNGの解像度（24〜1,200 ppi）",
            (Self::Resolution, false) => "PNG resolution (24–1,200 pixels per inch)",
            (Self::Note, true) => "ハイライトにメモを追加",
            (Self::Note, false) => "Add a note to the highlight",
        }
    }

    pub(super) async fn ask(
        self,
        initial: String,
        cx: &gpui::AsyncApp,
    ) -> anyhow::Result<Option<String>> {
        let (result, receive) = smol::channel::bounded(1);
        let ja = ui::vez_i18n::enabled();
        let bounds =
            cx.update(|cx| gpui::Bounds::centered(None, gpui::size(px(560.), px(190.)), cx));
        cx.open_window(
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |win, cx| {
                win.set_window_title(self.label(ja));
                let field = cx.new(|cx| {
                    let mut editor = editor::Editor::single_line(win, cx);
                    editor.set_text(initial, win, cx);
                    editor
                });
                win.focus(&field.focus_handle(cx), cx);
                cx.new(|_| TextInput {
                    kind: self,
                    field,
                    result,
                    ja,
                    error: None,
                })
            },
        )
        .await?;
        Ok(receive.recv().await.ok())
    }
}

struct TextInput {
    field: gpui::Entity<editor::Editor>,
    kind: Input,
    result: Sender<String>,
    ja: bool,
    error: Option<&'static str>,
}
impl TextInput {
    fn accept(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        let mut value = self.field.read(cx).text(cx).trim().to_owned();
        self.error = if matches!(self.kind, Input::Folder) {
            value = value.replace('\\', "/");
            (!ui::vez_i18n::valid_folder(&value)).then_some(if self.ja {
                "プロジェクト内の相対パスを指定してください。"
            } else {
                "Enter a relative path inside the project."
            })
        } else if matches!(self.kind, Input::Resolution)
            && !value.parse::<u32>().is_ok_and(|v| (24..=1200).contains(&v))
        {
            Some(if self.ja {
                "24〜1,200の整数を入力してください。"
            } else {
                "Enter a whole number from 24 to 1,200."
            })
        } else if value.encode_utf16().count() > 2048 || value.contains(['\n', '\r']) {
            Some(if self.ja {
                "2,048文字以内の1行で入力してください。"
            } else {
                "Enter one line of up to 2,048 characters."
            })
        } else {
            None
        };
        if self.error.is_some() {
            win.focus(&self.field.focus_handle(cx), cx);
            cx.notify();
            return;
        }
        let _ = self.result.try_send(value);
        win.remove_window();
    }
}
impl gpui::Render for TextInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_3()
            .gap_2()
            .bg(cx.theme().colors().editor_background)
            .key_context("VezWritingInput")
            .on_action(cx.listener(|this, _: &menu::Confirm, win, cx| this.accept(win, cx)))
            .on_action(|_: &menu::Cancel, win, _| win.remove_window())
            .child(Label::new(self.kind.label(self.ja)))
            .child(
                div()
                    .w_full()
                    .border_1()
                    .border_color(cx.theme().colors().border)
                    .p_1()
                    .child(self.field.clone()),
            )
            .when_some(self.error, |v, message| {
                v.child(Label::new(message).color(Color::Error))
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new(
                            "input-cancel",
                            if self.ja { "キャンセル" } else { "Cancel" },
                        )
                        .on_click(|_, win, _| win.remove_window()),
                    )
                    .child(
                        Button::new("input-ok", "OK")
                            .on_click(cx.listener(|this, _, win, cx| this.accept(win, cx))),
                    ),
            )
    }
}
