// SPDX-License-Identifier: GPL-3.0-or-later
//! Reports live in the workspace that requested them. The modal layer handles
//! click-away dismissal and returning focus to the source editor.
use super::*;
use gpui::{AnimationExt, DismissEvent};
use smol::channel::Sender;
use ui::vez_i18n::text as tr;
use workspace::notifications::{NotificationId, simple_message_notification::MessageNotification};

struct Report {
    title: &'static str,
    summary: bool,
    lines: usize,
    editor: Entity<Editor>,
    restore: Option<Sender<()>>,
}

impl EventEmitter<DismissEvent> for Report {}
impl workspace::ModalView for Report {}
impl Focusable for Report {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }
}

impl Render for Report {
    fn render(&mut self, win: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = win.viewport_size();
        let (width, height) = tool_layout::report_size(
            self.summary,
            self.lines,
            win.line_height().into(),
            viewport.width.into(),
            viewport.height.into(),
        );
        let header = h_flex()
            .flex_none()
            .px_2()
            .py_1()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().colors().border_variant)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(Label::new(self.title)),
            )
            .when_some(self.restore.clone(), |bar, send| {
                bar.child(
                    Button::new("restore-draft", ui::vez_i18n::Message::RestoreDraft.text())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            let _ = send.try_send(());
                            cx.emit(DismissEvent);
                        })),
                )
            })
            .child(
                Button::new("copy-report", tr("Copy all", "全文コピー")).on_click(cx.listener(
                    |report, _, _, cx| {
                        let text = report.editor.read(cx).text(cx);
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    },
                )),
            )
            .child(
                Button::new("close-report", tr("Close", "閉じる"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
            );
        let panel = v_flex()
            .id("vez-report")
            .occlude()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .elevation_3(cx)
            .overflow_hidden()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .capture_key_down(cx.listener(|_, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(DismissEvent);
                }
            }))
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p_2()
                    .bg(cx.theme().colors().editor_background)
                    .child(self.editor.clone()),
            )
            .when(self.restore.is_some(), |panel| {
                panel.child(
                    div().px_2().py_1().child(
                        Label::new(tr(
                            "Your file won’t change until you save it.",
                            "保存するまでディスク上の原稿は変わりません。",
                        ))
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                    ),
                )
            });
        let x = viewport.width * 0.5;
        let position = if self.summary {
            gpui::point(x, viewport.height - px(36.))
        } else {
            gpui::point(x, (viewport.height + px(height)) * 0.5)
        };
        let anchored = gpui::anchored()
            .anchor(gpui::Anchor::BottomCenter)
            .position(position)
            .snap_to_window_with_margin(px(12.));
        if self.summary && !cx.reduce_motion() {
            anchored.child(
                panel.with_animation(
                    "vez-summary-rise",
                    gpui::Animation::new(Duration::from_millis(150))
                        .with_easing(gpui::ease_out_quint()),
                    |view, delta| view.top(px(32. * (1. - delta))),
                ),
            )
        } else {
            anchored.child(panel)
        }
    }
}

pub(super) fn show(
    workspace: &WeakEntity<Workspace>,
    mode: &str,
    text: String,
    restore: Option<Sender<()>>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let title = match mode {
        "draft" => tr("Review draft", "下書きの変更を確認"),
        "tm-summary" => tr("Document summary", "原稿の統計"),
        "tm-ast" => tr("Typst syntax tree", "Typst の構文木"),
        "tm-server" => tr("Tinymist server statistics", "Tinymist サーバーの統計"),
        "tm-activity" => tr("Tinymist requests", "Tinymist の通信記録"),
        "tm-profile" => tr("Compilation time", "組版時間"),
        "tm-test" => tr("Test results", "テスト結果"),
        _ => tr("Coverage", "カバレッジ"),
    };
    let summary = mode == "tm-summary";
    workspace.update_in(cx, |ws, win, cx| {
        let build = move |win: &mut Window, cx: &mut Context<Report>| {
            let lines = text.lines().take(24).count();
            let editor = cx.new(|cx| {
                let mut e = Editor::multi_line(win, cx);
                let changes = restore.is_some().then(|| {
                    let mut rows = [0u32; 2];
                    for line in text.lines().skip(1) {
                        if line.starts_with("- ") {
                            rows[0] += 1;
                        }
                        if line.starts_with("+ ") {
                            rows[1] += 1;
                        }
                    }
                    rows
                });
                e.set_text(text, win, cx);
                if let Some([removed, added]) = changes {
                    struct Original;
                    struct Replacement;
                    let snapshot = e.buffer().read(cx).snapshot(cx);
                    let at = |row| snapshot.anchor_before(language::Point::new(row, 0));
                    if removed > 0 {
                        e.highlight_rows::<Original>(
                            at(1)..at(1 + removed),
                            |cx| cx.theme().status().deleted_background,
                            editor::RowHighlightOptions::default(),
                            cx,
                        );
                    }
                    if added > 0 {
                        e.highlight_rows::<Replacement>(
                            at(1 + removed)..at(1 + removed + added),
                            |cx| cx.theme().status().created_background,
                            editor::RowHighlightOptions::default(),
                            cx,
                        );
                    }
                }
                e.set_show_gutter(false, cx);
                e.set_show_indent_guides(false, cx);
                e.set_soft_wrap_mode(language::language_settings::SoftWrap::EditorWidth, cx);
                e.set_read_only(true);
                e
            });

            Report {
                title,
                summary,
                lines,
                editor,
                restore,
            }
        };
        if !ws.has_active_modal(win, cx) {
            ws.toggle_modal(win, cx, build);
            return;
        }
        // A slow profile can finish while a new picker or a draft decision
        // is open. Leave a single result available without stealing focus.
        let owner = cx.weak_entity();
        let pending = Cell::new(Some(build));
        ws.show_notification(NotificationId::unique::<Report>(), cx, |cx| {
            cx.new(|cx| {
                MessageNotification::new(title, cx)
                    .show_suppress_button(false)
                    .primary_message(tr("View report", "結果を表示"))
                    .primary_on_click(move |win, cx| {
                        if let Some(build) = pending.take() {
                            owner
                                .update(cx, |ws, cx| ws.toggle_modal(win, cx, build))
                                .ok();
                        }
                    })
            })
        });
    })?;
    Ok(())
}

// Recording requires typing into the document. Closing the notification
// or replacing it with a new recording drops the previous sender.
struct Recording;

pub(super) async fn recording(
    workspace: &WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<bool> {
    let (done, closed) = smol::channel::bounded(1);
    workspace.update(cx, |ws, cx| {
        ws.show_notification(NotificationId::unique::<Recording>(), cx, |cx| {
            cx.new(|cx| {
                MessageNotification::new(ui::vez_i18n::Message::ProfileInstructions.text(), cx)
                    .show_suppress_button(false)
                    .primary_message(tr("Stop recording", "記録を終了"))
                    .primary_on_click(move |_, _| {
                        let _ = done.try_send(());
                    })
            })
        });
    })?;
    Ok(closed.recv().await.is_ok())
}
