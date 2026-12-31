// SPDX-License-Identifier: GPL-3.0-or-later
//! Small multi-field prompts stay in the workspace. Preserve literal whitespace
//! in replacement text, support IME composition and native editor navigation.
use super::{writing_ui::writing_label as t, *};
use gpui::{AsyncWindowContext, DismissEvent};

pub(super) struct Field {
    title: &'static str,
    value: String,
    rows: u8,
    read_only: bool,
}
impl Field {
    pub fn line(title: &'static str, initial: &str) -> Self {
        Self {
            title,
            value: initial.into(),
            rows: 1,
            read_only: false,
        }
    }
    pub fn paragraph(title: &'static str, initial: &str) -> Self {
        Self {
            rows: 4,
            ..Self::line(title, initial)
        }
    }
    pub fn preview(title: &'static str, initial: &str) -> Self {
        Self {
            read_only: true,
            rows: 3,
            ..Self::line(title, initial)
        }
    }
}
struct Form {
    title: &'static str,
    submit: &'static str,
    fields: Vec<(Field, Entity<Editor>)>,
    result: smol::channel::Sender<Vec<String>>,
}
impl EventEmitter<DismissEvent> for Form {}
impl workspace::ModalView for Form {}
impl Focusable for Form {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.fields
            .iter()
            .find(|(field, _)| !field.read_only)
            .unwrap_or(&self.fields[0])
            .1
            .focus_handle(cx)
    }
}
impl Form {
    fn save(&mut self, cx: &mut Context<Self>) {
        let values = self
            .fields
            .iter()
            .filter(|(field, _)| !field.read_only)
            .map(|(_, editor)| editor.read(cx).text(cx))
            .collect();
        let _ = self.result.try_send(values);
        cx.emit(DismissEvent);
    }
    fn key(&mut self, e: &gpui::KeyDownEvent, win: &mut Window, cx: &mut Context<Self>) {
        let key = &e.keystroke;
        let submit = key.key == "enter" && (key.modifiers.control || key.modifiers.platform);
        if !(submit || matches!(key.key.as_str(), "escape" | "tab")) {
            return;
        }
        let Some(i) = self
            .fields
            .iter()
            .position(|(_, ed)| ed.focus_handle(cx).contains_focused(win, cx))
        else {
            return;
        };
        if self.fields[i]
            .1
            .update(cx, |ed, cx| {
                gpui::EntityInputHandler::marked_text_range(ed, win, cx)
            })
            .is_some()
        {
            return;
        }
        cx.stop_propagation();
        if submit {
            self.save(cx);
        } else if key.key == "escape" {
            cx.emit(DismissEvent);
        } else {
            let n = self.fields.len();
            for step in 1..=n {
                let j = (i + if key.modifiers.shift { n - step } else { step }) % n;
                if !self.fields[j].0.read_only {
                    win.focus(&self.fields[j].1.focus_handle(cx), cx);
                    break;
                }
            }
        }
    }
}
impl Render for Form {
    fn render(&mut self, win: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = win.viewport_size();
        let width = (f32::from(viewport.width) - 32.).clamp(1., 546.);
        let height = (f32::from(viewport.height) * 0.72).clamp(40., 590.);
        let line = f32::from(win.line_height()).max(20.);
        let mut body = v_flex()
            .id("writing-fields")
            .min_h_0()
            .w_full()
            .gap_2()
            .overflow_y_scroll();
        for (field, ed) in &self.fields {
            let focused = ed.focus_handle(cx).contains_focused(win, cx);
            let colors = cx.theme().colors();
            body = body.child(
                v_flex()
                    .gap_1()
                    .flex_none()
                    .child(
                        Label::new(field.title)
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(field.rows as f32 * line + 12.))
                            .p_1()
                            .border_1()
                            .rounded_md()
                            .bg(colors.editor_background)
                            .border_color(if focused {
                                colors.border_focused
                            } else {
                                colors.border_variant
                            })
                            .child(ed.clone()),
                    ),
            );
        }
        v_flex()
            .w(px(width))
            .max_h(px(height))
            .gap_2()
            .p_3()
            .rounded_lg()
            .elevation_3(cx)
            .overflow_hidden()
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .child(Label::new(self.title))
            .child(body)
            .child(
                h_flex()
                    .flex_none()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("writing-close", t("Cancel", "キャンセル"))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("writing-submit", self.submit)
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|v, _, _, cx| v.save(cx))),
                    ),
            )
    }
}

pub(super) async fn prompt(
    title: &'static str,
    submit: &'static str,
    fields: Vec<Field>,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Result<Option<Vec<String>>> {
    ensure!(!fields.is_empty(), "Missing fields");
    let (result, receive) = smol::channel::bounded(1);
    ws.update_in(cx, |ws, win, cx| {
        ws.toggle_modal(win, cx, move |win, cx| {
            let fields = fields
                .into_iter()
                .map(|mut field| {
                    let ed = cx.new(|cx| {
                        let mut ed = if field.rows > 1 {
                            Editor::multi_line(win, cx)
                        } else {
                            Editor::single_line(win, cx)
                        };
                        ed.set_text(std::mem::take(&mut field.value), win, cx);
                        ed.set_show_gutter(false, cx);
                        ed.set_show_indent_guides(false, cx);
                        if field.rows > 1 {
                            ed.set_soft_wrap_mode(
                                language::language_settings::SoftWrap::EditorWidth,
                                cx,
                            );
                        }
                        ed.set_read_only(field.read_only);
                        ed
                    });
                    (field, ed)
                })
                .collect();
            Form {
                title,
                submit,
                fields,
                result,
            }
        });
    })?;
    Ok(receive.recv().await.ok())
}
