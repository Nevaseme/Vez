// SPDX-License-Identifier: GPL-3.0-or-later
//! The navigator lives inside the reader so it also works in detached windows.
use super::*;
use std::path::Path;
use ui::vez_i18n::text as t;
use writing_picker::Picture;

type Target = (usize, String);

pub(super) struct Navigator {
    start: usize,
    count: usize,
    pictures: Vec<(Picture, String)>,
    targets: Vec<Target>,
    offset: usize,
    loading: Option<Task<()>>,
    error: Option<String>,
}

fn thumbnails(path: &Path, start: usize, count: usize) -> Result<Vec<(Picture, String)>> {
    let worker = preview_platform::helper("vez-pdf")?;
    let bytes = paper_pdf::run(
        compiler::command(&worker)
            .arg("pdf-thumbnails")
            .arg(path)
            .arg(start.to_string()),
        None,
        Duration::from_secs(20),
    )?;
    let (len, rest) = bytes
        .split_at_checked(4)
        .context("Missing PDF preview header")?;
    let len = u32::from_le_bytes(len.try_into()?) as usize;
    let (header, mut pixels) = rest
        .split_at_checked(len)
        .context("Incomplete PDF preview header")?;
    let header: Value = serde_json::from_slice(header)?;
    let items: Vec<(u32, u32, String)> = serde_json::from_value(header["items"].clone())?;
    ensure!(
        header["pages"] == count && items.len() == (count + 1 - start).min(4),
        "PDF page count changed"
    );
    let mut pictures = Vec::new();
    for (w, h, issues) in items {
        ensure!(
            (1..=192).contains(&w) && (1..=248).contains(&h),
            "Invalid thumbnail dimensions"
        );
        let (data, rest) = pixels
            .split_at_checked((w * h * 4) as usize)
            .context("Incomplete thumbnail")?;
        let rgba = image::RgbaImage::from_raw(w, h, data.to_vec()).context("Invalid thumbnail")?;
        pictures.push((Picture::bgra(rgba), issues));
        pixels = rest;
    }
    ensure!(pixels.is_empty(), "Unexpected thumbnail data");
    Ok(pictures)
}

fn bookmarks(path: &Path, count: usize) -> Result<Vec<Target>> {
    let report = paper_pdf::report(path, "inspect")?;
    ensure!(report["pages"] == count, "PDF page count changed");
    Ok(report["bookmarks"]
        .as_array()
        .context("Missing bookmarks")?
        .iter()
        .filter_map(|item| {
            let page = usize::try_from(item["page"].as_u64()?).ok()?;
            let title: String = item["title"]
                .as_str()?
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            ((1..=count).contains(&page) && !title.is_empty()).then_some((page, title))
        })
        .collect())
}

impl Navigator {
    fn release(&mut self, cx: &mut App) {
        for (picture, _) in self.pictures.drain(..) {
            cx.drop_image(picture.image, None);
        }
    }
}

impl PdfSurface {
    pub(super) fn clear_navigation(&mut self, cx: &mut App) {
        if let Some(mut nav) = self.navigator.take() {
            nav.release(cx);
        }
    }

    pub(super) fn browse(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        let view = self.view.read(cx);
        let (current, count, ..) = view.bar();
        if self.busy || count == 0 {
            return;
        }
        let targets = view
            .notes()
            .iter()
            .filter(|n| n.0 < count)
            .map(|n| {
                (
                    n.0 + 1,
                    format!("{} · {}", t("Highlight", "ハイライト"), n.3),
                )
            })
            .collect();
        let start = (current.saturating_sub(1) / 4) * 4 + 1;
        self.navigator = Some(Navigator {
            start,
            count,
            targets,
            offset: 0,
            pictures: Vec::new(),
            loading: None,
            error: None,
        });
        self.view.update(cx, |v, cx| v.hide(cx));
        win.focus(&self.focus, cx);
        self.load_group(start, true, cx);
    }

    fn load_group(&mut self, start: usize, initial: bool, cx: &mut Context<Self>) {
        let Some(nav) = &mut self.navigator else {
            return;
        };
        if nav.loading.is_some() || !(1..=nav.count).contains(&start) {
            return;
        }
        nav.start = start;
        nav.error = None;
        nav.release(cx);
        let count = nav.count;
        let path = self.path.clone();
        let stamp = self.stamp;
        let load = cx.background_spawn(async move {
            ensure!(stamp == Self::stamp(&path), "PDF changed. Reload it first.");
            let pictures = thumbnails(&path, start, count)?;
            let outline = initial.then(|| bookmarks(&path, count));
            ensure!(stamp == Self::stamp(&path), "PDF changed. Reload it first.");
            anyhow::Ok((pictures, outline))
        });
        nav.loading = Some(cx.spawn(async move |this, cx| {
            let result = load.await;
            this.update(cx, |s, cx| {
                let Some(nav) = &mut s.navigator else { return };
                nav.loading = None;
                match result {
                    Ok((pictures, outline)) => {
                        nav.pictures = pictures;
                        match outline {
                            Some(Ok(entries)) => nav.targets.extend(entries),
                            Some(Err(e)) => nav.error = Some(e.to_string()),
                            None => {}
                        }
                    }
                    Err(e) => nav.error = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn finish_navigation(&mut self, page: Option<usize>, cx: &mut Context<Self>) {
        self.clear_navigation(cx);
        if let Some(page) = page {
            self.view.update(cx, |v, cx| v.go_to_page(page, cx));
        }
        cx.notify();
    }

    pub(super) fn navigation(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let nav = self.navigator.as_ref().unwrap();
        let (start, last) = (nav.start, (nav.start + 3).min(nav.count));
        let loading = nav.loading.is_some();
        let mut pane = v_flex()
            .id("pdf-navigation")
            .size_full()
            .overflow_y_scroll()
            .p_3()
            .gap_2()
            .bg(cx.theme().colors().editor_background)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|s, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    s.finish_navigation(None, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("nav-close", t("Close", "閉じる"))
                            .on_click(cx.listener(|s, _, _, cx| s.finish_navigation(None, cx))),
                    )
                    .child(
                        Button::new("nav-prev", t("Previous pages", "前のページ"))
                            .disabled(loading || start == 1)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.load_group(start.saturating_sub(4), false, cx)
                            })),
                    )
                    .child(Label::new(format!("{start}–{last} / {}", nav.count)))
                    .child(
                        Button::new("nav-next", t("Next pages", "次のページ"))
                            .disabled(loading || last == nav.count)
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.load_group(last + 1, false, cx)),
                            ),
                    ),
            )
            .when(loading, |v| {
                v.child(Label::new(t("Loading…", "読み込み中…")))
            })
            .when_some(nav.error.clone(), |v, e| {
                v.child(Label::new(e).color(Color::Error))
            });
        let mut row = h_flex().flex_wrap().gap_2();
        for (i, (picture, issues)) in nav.pictures.iter().enumerate() {
            let page = start + i;
            row = row.child(
                v_flex()
                    .w(px(145.))
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id(("nav-thumbnail", page))
                            .w(px(132.))
                            .h(px(170.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .border_1()
                            .border_color(if page == self.view.read(cx).bar().0 {
                                cx.theme().colors().border_focused
                            } else {
                                cx.theme().colors().border
                            })
                            .cursor_pointer()
                            .child(
                                gpui::img(picture.image.clone())
                                    .w(px(picture.width * 0.66))
                                    .h(px(picture.height * 0.66)),
                            )
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.finish_navigation(Some(page), cx)),
                            ),
                    )
                    .child(
                        Button::new(
                            ("nav-page", page),
                            format!("{} {page}", t("Page", "ページ")),
                        )
                        .on_click(
                            cx.listener(move |s, _, _, cx| s.finish_navigation(Some(page), cx)),
                        ),
                    )
                    .when(!issues.is_empty(), |v| {
                        v.child(Label::new(issues.clone()).color(Color::Warning))
                    }),
            );
        }
        pane = pane.child(row);
        const LIMIT: usize = 32;
        if !nav.targets.is_empty() {
            let at = nav.offset;
            pane = pane.child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(Label::new(t(
                        "Bookmarks and highlights",
                        "しおりとハイライト",
                    )))
                    .when(nav.targets.len() > LIMIT, |v| {
                        v.child(
                            Button::new("nav-earlier", t("Previous", "前へ"))
                                .disabled(at == 0)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if let Some(nav) = &mut s.navigator {
                                        nav.offset = at.saturating_sub(LIMIT);
                                        cx.notify()
                                    }
                                })),
                        )
                        .child(
                            Button::new("nav-later", t("Next", "次へ"))
                                .disabled(at + LIMIT >= nav.targets.len())
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if let Some(nav) = &mut s.navigator {
                                        nav.offset = at + LIMIT;
                                        cx.notify()
                                    }
                                })),
                        )
                    }),
            );
            for (i, (page, label)) in nav.targets.iter().enumerate().skip(at).take(LIMIT) {
                let page = *page;
                pane = pane.child(
                    h_flex().child(
                        Button::new(
                            ("nav-target", i),
                            format!("{page}  ·  {}", label.chars().take(96).collect::<String>()),
                        )
                        .on_click(
                            cx.listener(move |s, _, _, cx| s.finish_navigation(Some(page), cx)),
                        ),
                    ),
                );
            }
        }
        pane.into_any_element()
    }
}
