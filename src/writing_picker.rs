// SPDX-License-Identifier: GPL-3.0-or-later
//! One native, searchable list for commands and document navigation.
use super::tool_catalog;
use gpui::AsyncWindowContext as Cx;
use gpui::{App, Context, DismissEvent, Focusable, Task, Window};
use picker::{Picker, PickerDelegate};
use smol::channel::{Receiver, Sender};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use ui::prelude::*;
use workspace::Workspace;

// Only short text prompts and explicitly detached documents need OS
// windows. Cap both on small displays, including taskbar/dock insets.
pub(super) fn window_options(input: bool, cx: &App) -> gpui::WindowOptions {
    let display = cx.active_display().or_else(|| cx.primary_display());
    let visible = display
        .as_ref()
        .map(|d| d.visible_bounds())
        .unwrap_or_else(|| gpui::Bounds::centered(None, gpui::size(px(960.), px(700.)), cx));
    let (w, h) = super::tool_layout::window_size(
        input,
        visible.size.width.into(),
        visible.size.height.into(),
    );
    gpui::WindowOptions {
        display_id: display.map(|d| d.id()),
        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::centered_at(
            visible.center(),
            gpui::size(px(w), px(h)),
        ))),
        ..Default::default()
    }
}

pub(super) async fn path_prompt(
    dir: &Path,
    name: &str,
    cx: &mut Cx,
) -> anyhow::Result<Option<PathBuf>> {
    Ok(cx
        .update(|_, cx| cx.prompt_for_new_path(dir, Some(name)))?
        .await??)
}
pub(super) async fn select(
    multiple: bool,
    folder: bool,
    cx: &mut Cx,
) -> anyhow::Result<Vec<PathBuf>> {
    Ok(cx
        .update(|_, cx| {
            cx.prompt_for_paths(gpui::PathPromptOptions {
                files: !folder,
                directories: folder,
                multiple,
                prompt: None,
            })
        })?
        .await??
        .unwrap_or_default())
}
pub(super) async fn ask(
    label: &'static str,
    initial: &str,
    cx: &mut Cx,
) -> anyhow::Result<Option<String>> {
    Input::Prompt(label).ask(initial.to_owned(), cx).await
}

struct Choices {
    title: Arc<str>,
    labels: Vec<(SharedString, String)>,
    tools: Vec<&'static tool_catalog::Tool>,
    research_only: bool,
    font_samples: bool,
    preview: Option<Picture>,
    matches: Vec<usize>,
    selected: usize,
    result: Sender<Option<usize>>,
}

pub(super) struct Picture {
    pub(super) image: Arc<gpui::RenderImage>,
    pub(super) width: f32,
    pub(super) height: f32,
}

impl Picture {
    pub(super) fn new(mut rgba: image::RgbaImage) -> Self {
        for pixel in rgba.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Self::bgra(rgba)
    }
    pub(super) fn bgra(data: image::RgbaImage) -> Self {
        Self {
            width: data.width() as f32,
            height: data.height() as f32,
            image: Arc::new(gpui::RenderImage::new(vec![image::Frame::new(data)])),
        }
    }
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
        let tools = &self.tools;
        let research_only = self.research_only;
        self.matches.clear();
        self.matches
            .extend(self.labels.iter().enumerate().filter_map(|(i, (_, key))| {
                let matched = if let Some(tool) = tools.get(i) {
                    tool_catalog::matches(tool, key, &query, research_only)
                } else {
                    key.contains(&query)
                };
                matched.then_some(i)
            }));
        self.selected = 0;
        Task::ready(())
    }
    fn render_header(
        &self,
        win: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Option<gpui::AnyElement> {
        let picture = self.preview.as_ref()?;
        let viewport = win.viewport_size();
        let max_width = (f32::from(viewport.width) * 0.68).min(360.);
        let max_height = (f32::from(viewport.height) * 0.22).min(200.);
        let scale = (max_width / picture.width)
            .min(max_height / picture.height)
            .min(1.);
        Some(
            div()
                .flex()
                .justify_center()
                .w_full()
                .bg(gpui::white())
                .child(
                    gpui::img(picture.image.clone())
                        .w(px(picture.width * scale))
                        .h(px(picture.height * scale)),
                )
                .into_any_element(),
        )
    }
    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Option<Self::ListItem> {
        let index = *self.matches.get(ix)?;
        let label = self.labels.get(index)?.0.clone();
        Some(
            ui::ListItem::new(ix)
                .inset(true)
                .toggle_state(selected)
                .aria_role(gpui::Role::ListItem)
                .aria_label(label.clone())
                .child(Label::new(label.clone()))
                .when_some(self.tools.get(index), |item, tool| {
                    let (en, ja) = tool.group.labels();
                    item.end_slot(
                        Label::new(ui::vez_i18n::text(en, ja))
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                })
                .when(self.font_samples, |item| {
                    // Picker::uniform_list builds samples only for the visible rows.
                    item.child(
                        div()
                            .ml_2()
                            .font_family(label)
                            .child("Aa 0123 αβ ∑∫ 日本語"),
                    )
                }),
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
    pick_list(ws, win, cx, title, labels, false)
}

pub(super) fn pick_list(
    ws: &mut Workspace,
    win: &mut Window,
    cx: &mut Context<Workspace>,
    title: &'static str,
    labels: Vec<String>,
    font_samples: bool,
) -> Receiver<Option<usize>> {
    choices(ws, win, cx, title, labels, font_samples, None)
}

pub(super) async fn preview(
    title: &'static str,
    labels: Vec<String>,
    picture: Option<Picture>,
    ws: &gpui::WeakEntity<Workspace>,
    cx: &mut Cx,
) -> anyhow::Result<Option<usize>> {
    let recv = ws.update_in(cx, |ws, win, cx| {
        choices(ws, win, cx, title, labels, false, picture)
    })?;
    Ok(recv.recv().await.ok().flatten())
}

fn choices(
    ws: &mut Workspace,
    win: &mut Window,
    cx: &mut Context<Workspace>,
    title: &'static str,
    labels: Vec<String>,
    font_samples: bool,
    preview: Option<Picture>,
) -> Receiver<Option<usize>> {
    let (send, recv) = smol::channel::bounded(1);
    let list = Choices {
        preview,
        font_samples,
        tools: Vec::new(),
        research_only: false,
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
    ws.toggle_modal(win, cx, move |win, cx| {
        if let Some(picture) = &list.preview {
            let image = picture.image.clone();
            cx.on_release(move |_, cx| cx.drop_image(image, None))
                .detach();
        }
        Picker::uniform_list(list, win, cx)
    });
    recv
}

pub(super) fn open_catalog(
    ws: &mut Workspace,
    editor: Option<gpui::Entity<editor::Editor>>,
    research_only: bool,
    win: &mut Window,
    cx: &mut Context<Workspace>,
) {
    use ui::vez_i18n::text as tr;
    let ext = editor
        .as_ref()
        .and_then(|ed| {
            let buf = ed.read(cx).buffer().read(cx).as_singleton()?;
            let path = buf.read(cx).file()?.as_local()?.abs_path(cx);
            Some(path.extension()?.to_str()?.to_ascii_lowercase())
        })
        .unwrap_or_default();
    let tools: Vec<_> = tool_catalog::visible(&ext, research_only).collect();
    let title = if research_only {
        tr("Research tools", "研究ツール")
    } else {
        tr("Writing and research tools", "執筆・研究ツール")
    };
    let (send, recv) = smol::channel::bounded(1);
    let commands: Vec<_> = tools.iter().map(|t| t.id).collect();
    let list = Choices {
        title: title.into(),
        matches: tools
            .iter()
            .enumerate()
            .filter_map(|(i, t)| tool_catalog::matches(t, "", "", research_only).then_some(i))
            .collect(),
        labels: tools
            .iter()
            .map(|t| (tr(t.en, t.ja).into(), t.search_key()))
            .collect(),
        tools,
        research_only,
        font_samples: false,
        preview: None,
        selected: 0,
        result: send,
    };
    ws.toggle_modal(win, cx, move |win, cx| Picker::uniform_list(list, win, cx));
    cx.spawn_in(win, async move |ws, cx| {
        if let Ok(Some(index)) = recv.recv().await
            && let Some(&kind) = commands.get(index)
        {
            ws.update_in(cx, |ws, win, cx| {
                super::writing_command(ws, editor, kind, win, cx)
            })
            .ok();
        }
    })
    .detach();
}

#[derive(Clone, Copy)]
pub(super) enum Input {
    Prompt(&'static str),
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
            (Self::Prompt(title), _) => title,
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
        let options = cx.update(|cx| window_options(true, cx));
        cx.open_window(options, move |win, cx| {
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
        })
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
