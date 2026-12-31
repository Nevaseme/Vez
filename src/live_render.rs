// SPDX-License-Identifier: GPL-3.0-or-later
use super::arrange::layout_text;
use super::*;

impl Render for Live {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (page, total, percent, back, forward) = self.bar();
        let bar = (page, total, percent, back, forward, self.compact());
        if self.last_bar != Some(bar) {
            self.reading_page.store(page - 1, Ordering::Relaxed);
            self.last_bar = Some(bar);
            let owner = self.origin.as_ref().map(|x| x.0.clone());
            let id = cx.entity_id();
            cx.defer(move |cx| {
                let Some(owner) = owner else { return };
                owner
                    .update(cx, |p, cx| {
                        if p.live.as_ref().is_some_and(|v| v.entity_id() == id) {
                            cx.notify();
                            cx.emit(());
                        }
                    })
                    .ok();
            });
        }
        #[cfg(windows)]
        {
            self.window = Some(Window::window_handle(window));
        }
        if !self.visible {
            self.trim_hidden = None;
            self.visible = true;
            self.refresh(cx);
            if self.follow && self.ready.get_mut().is_none() {
                let owner = self.origin.as_ref().map(|x| x.0.clone());
                cx.defer(move |cx| {
                    if let Some(owner) = owner {
                        owner.update(cx, |p, cx| p.schedule_sync(cx)).ok();
                    }
                });
            }
        }
        let weak = cx.weak_entity();
        let container = div()
            .relative()
            .when(self.dark, |d| d.bg(gpui::rgb(0x212121)))
            .flex_1()
            .w_full()
            .min_h_0()
            .overflow_hidden()
            .track_focus(&self.reading.focus)
            .on_key_down(cx.listener(Self::key))
            .on_scroll(cx.listener(Self::wheel))
            .on_pinch(cx.listener(|v, e: &gpui::PinchEvent, _, cx| {
                v.zoom(1. + e.delta, Some(v.pos(e.position)), cx)
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(|v, e: &gpui::MouseMoveEvent, win, cx| {
                if e.pressed_button == Some(MouseButton::Left) && v.arrangement.is_some() {
                    v.move_figure(e.position, e.modifiers.alt, cx);
                }
                if e.pressed_button == Some(MouseButton::Left) && v.reading.anchor.is_some() {
                    v.interact(e.position, false, false, win, cx);
                }
                if let Some(grab) = v.drag {
                    if e.pressed_button != Some(MouseButton::Left) {
                        v.drag = None;
                        return;
                    }
                    let y = v.pos(e.position).1;
                    let previous = (v.layout.x, v.layout.y);
                    v.layout.scroll_to_pointer(y, Some(grab));
                    v.manual_scroll(previous, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, e: &gpui::MouseUpEvent, win, cx| {
                    v.drag = None;
                    if v.arrangement.is_some() {
                        v.release_figure(e, cx);
                    } else {
                        v.interact(e.position, true, e.modifiers.control, win, cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    if let Some(a) = &mut v.arrangement {
                        a.drag = None;
                        cx.notify();
                    }
                    v.drag = None;
                    v.reading.anchor = None;
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, win, cx| {
                        let Some(view) = weak.upgrade() else { return };
                        let v = view.read(cx);
                        let scale = win.scale_factor();
                        if v.viewport != bounds || v.scale != scale {
                            let weak = weak.clone();
                            cx.defer(move |cx| {
                                weak.update(cx, |v, cx| v.measure(bounds, scale, cx)).ok();
                            });
                        }
                        view.read(cx).paint(bounds, win);
                    },
                )
                .size_full(),
            );
        let floating = self.origin.as_ref().filter(|(_, host)| {
            self.session.is_some() && host.window_id() != Window::window_handle(window).window_id()
        });
        if floating.is_none()
            && self.arrangement.is_none()
            && self.issue.is_none()
            && self.failure.is_none()
            && self.revision != 0
        {
            return self.with_controls(container, window, cx).into_any_element();
        }
        let mut body = v_flex().flex_1().min_h_0().w_full();
        if let Some(a) = &self.arrangement {
            let status = if let Some(d) = &a.drag {
                let t = d.target;
                format!(
                    "{}  {}   X {:+.2} mm    Y {:+.2} mm    {:.1}%",
                    d.warning.unwrap_or(""),
                    if t.overlay { "place" } else { "move" },
                    t.x,
                    t.y,
                    t.percent
                )
            } else {
                a.status.clone()
            };
            body = body.child(
                h_flex()
                    .px_2()
                    .gap_2()
                    .child(
                        Button::new("finish-arrange", layout_text("Done", "完了")).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.arrangement = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(status),
                    ),
            );
        }
        if let Some((owner, _)) = floating {
            body = body.child(h_flex().justify_end().px_2().child(follow_button(
                owner.clone(),
                self.follow,
                cx.global::<Features>().always_follow,
            )));
        }
        if let Some(issue) = self.issue.as_ref() {
            let at = issue.clone();
            let button = Button::new("typst-problem", issue.label.clone())
                .color(Color::Error)
                .tooltip(ui::Tooltip::text(issue.detail.clone()))
                .on_click(cx.listener(move |v, _, _, cx| {
                    let Some((owner, window)) = v.origin.clone() else {
                        return;
                    };
                    let issue = at.clone();
                    cx.defer(move |cx| {
                        window
                            .update(cx, |_, win, cx| {
                                win.activate_window();
                                owner
                                    .update(cx, |p, cx| {
                                        p.go_range(issue.file, issue.range, win, cx)
                                    })
                                    .ok();
                            })
                            .ok();
                    });
                }));
            body = body.child(
                h_flex()
                    .w_full()
                    .px_2()
                    .gap_1()
                    .flex_wrap()
                    .child(button)
                    .when(!self.pages.is_empty(), |row| {
                        row.child(Label::new("Last valid preview").color(Color::Muted))
                    }),
            );
        } else if let Some(message) = &self.failure {
            body = body.child(
                div()
                    .px_2()
                    .text_sm()
                    .child(message.clone())
                    .when(self.paused() && !self.pages.is_empty(), |d| {
                        d.child(" Showing last valid preview.")
                    }),
            );
        } else if self.revision == 0 && !self.pages.is_empty() {
            body = body.child(div().px_2().text_sm().child("Last valid preview"));
        } else if self.pages.is_empty() && self.revision == 0 {
            body = body.child(div().px_2().text_sm().child("Waiting for Tinymist…"));
        }
        body.child(self.with_controls(container, window, cx))
            .into_any_element()
    }
}
