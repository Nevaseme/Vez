// SPDX-License-Identifier: GPL-3.0-or-later
//! Preview toolbar, floating window and switching between Live and saved output.
use super::*;

enum PrintedOutput {
    Pdf(Arc<saved_preview::Output>, String),
    Page(Arc<gpui::RenderImage>, u32, u32),
}

impl PrintedOutput {
    async fn render(
        mode: Mode,
        path: &std::path::Path,
        root: &std::path::Path,
        options: &Value,
        force: bool,
        page: u32,
        cache: &mut Option<Box<saved_preview::PageCache>>,
    ) -> Result<Self> {
        match mode {
            Mode::Page => {
                let output = cache
                    .get_or_insert_with(Default::default)
                    .page(
                        &preview_platform::tinymist()?,
                        root,
                        path,
                        options,
                        page,
                        force,
                    )
                    .await?;
                let (number, total) = output.page.context("Missing page number")?;
                // Decode on the compile executor. The file cache retains
                // compressed pages only, and a mounted page owns one texture.
                let reader = image::ImageReader::with_format(
                    std::io::BufReader::new(std::fs::File::open(&output.path)?),
                    image::ImageFormat::Png,
                );
                let page = writing_picker::Picture::new(reader.decode()?.into_rgba8());
                Ok(Self::Page(page.image, number, total))
            }
            Mode::Pdf | Mode::Draft | Mode::Edit => {
                let binary = preview_platform::tinymist()?;
                let (file, stamp) = match mode {
                    Mode::Edit => document_files::editable(&binary, root, path, options).await?,
                    Mode::Draft => (
                        document_files::draft(&binary, root, path, options).await?,
                        String::new(),
                    ),
                    _ => (
                        saved_preview::pdf(&binary, root, path, options).await?,
                        String::new(),
                    ),
                };
                Ok(Self::Pdf(file, stamp))
            }
            Mode::Live => anyhow::bail!("Live preview uses the language server"),
        }
    }
}

pub(super) struct PrintedPage(Arc<gpui::RenderImage>);
impl Render for PrintedPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("typst-page")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .child(gpui::img(self.0.clone()).w_full().h_auto())
    }
}

pub(super) fn follow_button(
    owner: WeakEntity<Preview>,
    following: bool,
    always: bool,
) -> ui::IconButton {
    use ui::vez_i18n::label as tr;
    let label = tr(if always {
        "Center on cursor"
    } else if following {
        "Pause following"
    } else {
        "Return to cursor and resume following"
    });
    ui::IconButton::new("follow", ui::IconName::Crosshair)
        .aria_label(label)
        .toggle_state(following)
        .selected_icon_color(Color::Accent)
        .tooltip(ui::Tooltip::text(label))
        .on_click(move |_, _, cx| {
            owner.update(cx, |p, cx| p.toggle(cx)).ok();
        })
}

pub(super) struct Floating {
    pub(super) live: Option<Entity<Live>>,
    raster: Option<Entity<PrintedPage>>,
}

impl Render for Floating {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if let Some(live) = &self.live {
            return v_flex().size_full().child(live.clone()).into_any_element();
        }
        if let Some(page) = &self.raster {
            return v_flex().size_full().child(page.clone()).into_any_element();
        }
        div().size_full().into_any_element()
    }
}

impl Preview {
    pub(super) fn clear_page(&mut self, cx: &mut App) {
        self.page_cache = None;
        self.raster = None;
        if let Some(handle) = self.floating {
            handle
                .update(cx, |f, _, cx| {
                    f.raster = None;
                    cx.notify();
                })
                .ok();
        }
    }
    fn mount_page(
        &mut self,
        image: Arc<gpui::RenderImage>,
        index: u32,
        total: u32,
        cx: &mut Context<Self>,
    ) {
        self.page = index;
        self.pages = total;
        let page = cx.new(|cx: &mut Context<PrintedPage>| {
            cx.on_release(|page, cx| cx.drop_image(page.0.clone(), None))
                .detach();
            PrintedPage(image)
        });
        if let Some(handle) = self.floating {
            handle
                .update(cx, |f, _, cx| {
                    f.raster = Some(page.clone());
                    cx.notify();
                })
                .ok();
        }
        self.raster = Some(page);
    }
    pub(super) fn mount_live(&mut self, view: Entity<Live>, cx: &mut Context<Self>) {
        if let Some(handle) = self.floating {
            handle
                .update(cx, |f, _, cx| {
                    f.live = Some(view.clone());
                    cx.notify();
                })
                .ok();
        }
        self.live = Some(view);
        cx.notify();
    }

    pub(super) fn float(&mut self, _win: &mut Window, cx: &mut Context<Self>) {
        if self.moving {
            return;
        }
        if let Some(handle) = self.floating.take() {
            handle
                .update(cx, |_, win, _| {
                    win.remove_window();
                })
                .ok();
            cx.notify();
            return;
        }
        self.moving = true;
        let preview = cx.weak_entity();
        let options = writing_picker::window_options(false, cx);
        let task = cx.open_window(options, move |win, cx| {
            win.set_window_title("Typst Preview");
            win.on_window_should_close(cx, move |_, cx| {
                preview
                    .update(cx, |p, cx| {
                        p.floating = None;
                        cx.notify();
                    })
                    .ok();
                true
            });
            cx.new(|_| Floating {
                live: None,
                raster: None,
            })
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            if this.upgrade().is_none() {
                if let Ok(h) = result {
                    h.update(cx, |_, w, _| w.remove_window()).ok();
                }
                return;
            }
            this.update(cx, |p, cx| {
                p.moving = false;
                if let Some(handle) = result.log_err() {
                    if handle
                        .update(cx, |f, _, cx| {
                            f.raster = p.raster.clone();
                            f.live = p.live.clone();
                            cx.notify();
                        })
                        .is_ok()
                    {
                        p.floating = Some(handle);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn root_editor(&self, cx: &App) -> Option<Entity<Editor>> {
        self.workspace
            .upgrade()?
            .read(cx)
            .items_of_type::<Editor>(cx)
            .find(|e| source(e, cx).as_ref() == Some(&self.root))
    }
    pub(super) fn tool(&mut self, kind: &'static str, win: &mut Window, cx: &mut Context<Self>) {
        if matches!(kind, "refs" | "check") {
            self.research_open(kind == "check", cx);
            return;
        }
        // Workspace commands can read or replace this very preview. A
        // Context::defer_in callback would hold its update lease again.
        let origin = cx.weak_entity();
        win.defer(cx, move |win, cx| {
            let Some(view) = origin.upgrade() else { return };
            let preview = view.read(cx);
            let editor = if matches!(kind, "outline" | "export-pdf" | "writing-arrange") {
                preview.root_editor(cx).or_else(|| preview.editor.upgrade())
            } else {
                preview.editor.upgrade()
            };
            let (Some(ws), Some(editor)) = (preview.workspace.upgrade(), editor) else {
                return;
            };
            ws.update(cx, |ws, cx| {
                if kind == "choose" {
                    if let Some(file) = source(&editor, cx) {
                        choose_document(ws, editor, file, win, cx);
                    }
                    return;
                }
                win.focus(&editor.focus_handle(cx), cx);
                if let Some(mode) = kind.strip_prefix("writing-") {
                    writing_command(ws, Some(editor), mode, win, cx);
                } else {
                    run_editor_tool(ws, editor, kind, win, cx);
                }
            });
        });
    }
    pub(super) fn tools(&self, cx: &Context<Self>) -> impl IntoElement {
        use ui::{ContextMenu, IconButton, IconName, PopoverMenu, Tooltip};
        let mut row = h_flex().flex_wrap().w_full().px_2().py_1().gap_1();
        let owner = cx.weak_entity();
        let features = *cx.global::<Features>();
        let mode = self.mode;
        let low = self.light.is_some();
        let compact = self.live.as_ref().is_some_and(|v| v.read(cx).compact());
        use ui::vez_i18n::label as tr;
        let label = match mode {
            Mode::Live => "Live",
            Mode::Pdf => "PDF",
            Mode::Edit => "Edit PDF",
            Mode::Draft => "Draft",
            Mode::Page => "Low RAM",
        };
        row = row.child(
            PopoverMenu::new("typst-mode")
                .trigger(
                    Button::new("choose-mode", tr(label))
                        .end_icon(ui::Icon::new(IconName::ChevronDown)),
                )
                .menu(move |w, c| {
                    let owner = owner.clone();
                    Some(ContextMenu::build(w, c, move |mut menu, _, _| {
                        for (next, title) in [
                            (Mode::Live, "Live"),
                            (Mode::Pdf, "PDF"),
                            (Mode::Edit, "Edit PDF (Preview)"),
                            (Mode::Draft, "Draft"),
                            (Mode::Page, "Low RAM"),
                        ] {
                            if (next == Mode::Edit && !features.edit_pdf)
                                || (next == Mode::Draft && !features.draft)
                                || (next == Mode::Page && !features.low_ram && !low)
                            {
                                continue;
                            }
                            let target = owner.clone();
                            menu = menu.entry(tr(title), None, move |win, cx| {
                                target
                                    .update(cx, |p, cx| {
                                        if next == Mode::Page {
                                            if p.light.is_none() {
                                                p.toggle_light(win, cx)
                                            }
                                        } else {
                                            p.switch(next, win, cx)
                                        }
                                    })
                                    .ok();
                            });
                        }
                        menu
                    }))
                }),
        );
        if let Some(live) = &self.live {
            let (page, total, percent, back, forward) = live.read(cx).bar();
            if self.slides && self.mode == Mode::Live {
                for (id, icon, number) in [
                    ("slide-prev", IconName::ArrowLeft, page.saturating_sub(1)),
                    ("slide-next", IconName::ArrowRight, page + 1),
                ] {
                    row = row.child(
                        IconButton::new(id, icon)
                            .aria_label(tr(if id == "slide-prev" {
                                "Previous slide"
                            } else {
                                "Next slide"
                            }))
                            .disabled(number == 0 || number > total)
                            .on_click(cx.listener(move |p, _, _, cx| {
                                if let Some(v) = &p.live {
                                    v.update(cx, |v, cx| {
                                        v.go_to_page(number, cx);
                                        v.fit("page", cx);
                                    });
                                }
                            })),
                    );
                }
            }
            for (id, icon, title, enabled, next) in [
                ("back", IconName::ArrowLeft, "Back (Alt+Left)", back, false),
                (
                    "forward",
                    IconName::ArrowRight,
                    "Forward (Alt+Right)",
                    forward,
                    true,
                ),
            ] {
                if compact || self.slides && self.mode == Mode::Live {
                    continue;
                }
                row = row.child(
                    IconButton::new(id, icon)
                        .aria_label(tr(title))
                        .disabled(!enabled)
                        .tooltip(Tooltip::text(tr(title)))
                        .on_click(cx.listener(move |p, _, _, cx| {
                            if let Some(v) = &p.live {
                                v.update(cx, |v, cx| v.travel(next, cx));
                            }
                        })),
                );
            }
            row = row.child(
                Button::new("typst-page-number", format!("{page} / {total}"))
                    .tooltip(Tooltip::text(tr("Go to page (Ctrl+G)")))
                    .on_click(cx.listener(|p, _, _, cx| {
                        if let Some(v) = &p.live {
                            v.update(cx, |v, cx| v.enter_page(cx));
                        }
                    })),
            );
            let view = live.downgrade();
            if !compact {
                row = row.child(
                    IconButton::new("out", IconName::Dash)
                        .aria_label(tr("Zoom out"))
                        .tooltip(Tooltip::text(tr("Zoom out")))
                        .on_click(cx.listener(|p, _, _, cx| p.zoom(-1, cx))),
                );
            }
            row = row.child(
                PopoverMenu::new("zoom-presets")
                    .trigger(Button::new("zoom", format!("{percent}%")))
                    .menu(move |w, c| {
                        let view = view.clone();
                        Some(ContextMenu::build(w, c, move |mut menu, _, _| {
                            for (title, kind) in [
                                ("Fit width", "width"),
                                ("Fit page", "page"),
                                ("100%", "actual"),
                                ("Zoom in", "in"),
                                ("Zoom out", "out"),
                            ] {
                                if !compact && matches!(kind, "in" | "out") {
                                    continue;
                                }
                                let view = view.clone();
                                menu = menu.entry(tr(title), None, move |_, cx| {
                                    view.update(cx, |v, cx| v.fit(kind, cx)).ok();
                                });
                            }
                            menu
                        }))
                    }),
            );
            if !compact {
                row = row.child(
                    IconButton::new("in", IconName::Plus)
                        .aria_label(tr("Zoom in"))
                        .tooltip(Tooltip::text(tr("Zoom in")))
                        .on_click(cx.listener(|p, _, _, cx| p.zoom(1, cx))),
                );
            }
            if mode == Mode::Live {
                row = row.child(follow_button(
                    cx.weak_entity(),
                    self.follow,
                    self.preferences.always_follow,
                ));
            }
            row = row.child(
                IconButton::new("find", IconName::MagnifyingGlass)
                    .aria_label(tr("Find (Ctrl+F)"))
                    .tooltip(Tooltip::text(tr("Find (Ctrl+F)")))
                    .on_click(cx.listener(|p, _, _, cx| {
                        if let Some(live) = &p.live {
                            live.update(cx, |v, cx| v.find(cx));
                        }
                    })),
            );
            if !compact && matches!(mode, Mode::Live | Mode::Pdf | Mode::Edit) {
                row = row.child(
                    Button::new(
                        "export-pdf",
                        if self.exporting {
                            tr("Saving…")
                        } else {
                            tr("Save PDF")
                        },
                    )
                    .tooltip(Tooltip::text(if mode == Mode::Live {
                        tr("Export including unsaved edits")
                    } else {
                        tr("Export saved source files")
                    }))
                    .disabled(self.exporting || self.pdf_job.is_some() || self.failed)
                    .on_click(cx.listener(|p, _, win, cx| p.save_preview(win, cx))),
                );
            }
        }
        if self.mode == Mode::Page {
            row = row
                .child(
                    Button::new("prev-page", "‹")
                        .disabled(self.page <= 1)
                        .on_click(cx.listener(|p, _, w, cx| p.turn_page(-1, w, cx))),
                )
                .child(
                    div()
                        .text_sm()
                        .child(format!("{} / {}", self.page, self.pages)),
                )
                .child(
                    Button::new("next-page", "›")
                        .disabled(self.page >= self.pages)
                        .on_click(cx.listener(|p, _, w, cx| p.turn_page(1, w, cx))),
                );
        }
        if self.failed {
            row = row.child(
                Button::new("retry", tr("Retry"))
                    .on_click(cx.listener(|p, _, w, cx| p.restart(w, cx))),
            );
        }
        let owner = cx.weak_entity();
        let floating = self.floating.is_some();
        let slides = self.slides;
        let browsing = self.browsing;
        if floating {
            row = row.child(
                Button::new("dock", tr("Dock")).on_click(cx.listener(|p, _, w, cx| p.float(w, cx))),
            );
        }
        row.child(
            PopoverMenu::new("preview-tools")
                .trigger_with_tooltip(
                    IconButton::new("tools", IconName::Ellipsis).aria_label(tr("Tools")),
                    Tooltip::text(tr("Tools")),
                )
                .anchor(gpui::Anchor::TopRight)
                .menu(move |w, c| {
                    let owner = owner.clone();
                    Some(ContextMenu::build(w, c, move |mut menu, _, _| {
                        if mode == Mode::Live {
                            let target = owner.clone();
                            menu = menu.entry(
                                tr(if browsing {
                                    "Keep current document"
                                } else {
                                    "Preview active file"
                                }),
                                None,
                                move |win, cx| {
                                    target
                                        .update(cx, |p, cx| {
                                            p.browsing = !p.browsing;
                                            if p.browsing
                                                && let Some(editor) = p.editor.upgrade()
                                                && let Some(file) = source(&editor, cx)
                                            {
                                                p.set_document(file, win, cx);
                                            }
                                            cx.notify();
                                        })
                                        .ok();
                                },
                            );
                            let target = owner.clone();
                            menu = menu.entry(tr("Show cursor once"), None, move |_, cx| {
                                target
                                    .update(cx, |p, cx| p.sync_cursor(CursorSync::Reveal, cx))
                                    .ok();
                            });
                            let target = owner.clone();
                            menu = menu.entry(tr("Open in browser"), None, move |_, cx| {
                                target
                                    .update(cx, |p, cx| {
                                        if p.session.is_some() && p.mapping_port != 0 {
                                            cx.open_url(&format!(
                                                "http://127.0.0.1:{}/",
                                                p.mapping_port
                                            ));
                                        }
                                    })
                                    .ok();
                            });
                            let target = owner.clone();
                            menu = menu.entry(
                                tr(if slides {
                                    "Document view"
                                } else {
                                    "Slide view"
                                }),
                                None,
                                move |win, cx| {
                                    target
                                        .update(cx, |p, cx| {
                                            p.slides = !p.slides;
                                            p.bookmark = p.position(cx);
                                            p.restart(win, cx);
                                        })
                                        .ok();
                                },
                            );
                        }
                        if compact {
                            if matches!(mode, Mode::Live | Mode::Pdf | Mode::Edit) {
                                let t = owner.clone();
                                menu = menu.entry(tr("Save PDF"), None, move |w, c| {
                                    t.update(c, |p, c| p.save_preview(w, c)).ok();
                                });
                            }
                            for (name, next) in [("Back", false), ("Forward", true)] {
                                let t = owner.clone();
                                menu = menu.entry(tr(name), None, move |_, c| {
                                    t.update(c, |p, c| {
                                        if let Some(v) = &p.live {
                                            v.update(c, |v, c| v.travel(next, c));
                                        }
                                    })
                                    .ok();
                                });
                            }
                            menu = menu.separator();
                        }
                        let target = owner.clone();
                        menu = menu
                            .entry(
                                if floating {
                                    tr("Dock")
                                } else {
                                    tr("Open in separate window")
                                },
                                None,
                                move |win, cx| {
                                    target.update(cx, |p, cx| p.float(win, cx)).ok();
                                },
                            )
                            .separator();
                        for (kind, title) in [
                            ("choose", "Preview document…"),
                            ("outline", "Outline"),
                            ("refs", "Figures, tables & equations"),
                            ("check", "Check document"),
                            ("table", "Insert table"),
                            ("writing-grid", "Edit table…"),
                            ("writing-arrange", "Arrange figures and tables…"),
                            ("image", "Insert image"),
                            ("writing-cite", "Citations…"),
                            ("writing-writing", "Writing tools…"),
                            ("writing-research", "Research tools…"),
                        ] {
                            if kind == "writing-arrange" && mode != Mode::Live {
                                continue;
                            }
                            if kind == "refs" && !ui::vez_i18n::option("panel") {
                                continue;
                            }
                            let target = owner.clone();
                            menu = menu.entry(tr(title), None, move |w, c| {
                                target.update(c, |p, c| p.tool(kind, w, c)).ok();
                            });
                        }
                        menu.separator().entry(tr("Refresh"), None, move |w, c| {
                            owner.update(c, |p, c| p.restart(w, c)).ok();
                        })
                    }))
                }),
        )
    }
    fn turn_page(&mut self, direction: i32, win: &mut Window, cx: &mut Context<Self>) {
        let page = self
            .page
            .saturating_add_signed(direction)
            .clamp(1, self.pages);
        if self.page != page {
            self.page = page;
            self.compile_pdf(win, false, cx);
        }
    }
    pub(super) fn resume(&mut self, cx: &mut App) {
        let Some(registration) = self.light.take() else {
            return;
        };
        let project = self.project.clone();
        let buffer = self.root.clone();
        cx.defer(move |cx| {
            project.update(cx, |project, cx| {
                // Restart only Tinymist. The editor clears its registrations on
                // LanguageServerRemoved, including those for hidden chapters.
                let mut buffers = project
                    .opened_buffers(cx)
                    .into_iter()
                    .filter(|b| {
                        path_of(b, cx).is_some()
                            && b.read(cx).file().map(|f| f.worktree_id(cx))
                                == buffer.read(cx).file().map(|f| f.worktree_id(cx))
                    })
                    .collect::<Vec<_>>();
                if !buffers.contains(&buffer) {
                    buffers.push(buffer.clone());
                }
                let name = LanguageServerName::new_static("tinymist");
                if project
                    .language_server_id_for_name(buffer.read(cx), &name, cx)
                    .is_none()
                {
                    project.restart_language_servers_for_buffers(
                        buffers,
                        [lsp::LanguageServerSelector::Name(name)]
                            .into_iter()
                            .collect(),
                        cx,
                    );
                }
            });
            // The restart runs asynchronously and ignores buffers that are
            // no longer registered. Keep the root alive until Zed assigns a server.
            cx.spawn(async move |cx| {
                let _registration = registration;
                for _ in 0..80 {
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    if cx.update(|cx| {
                        project
                            .read(cx)
                            .language_server_id_for_name(
                                buffer.read(cx),
                                &LanguageServerName::new_static("tinymist"),
                                cx,
                            )
                            .is_some()
                    }) {
                        break;
                    }
                }
            })
            .detach();
        });
    }
    pub(super) fn toggle_light(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        if !cx.global::<Features>().low_ram && self.light.is_none() {
            return;
        }
        if self.light.is_some() {
            self.switch(Mode::Live, win, cx);
            return;
        }
        let Some((server, _)) = self.lookup(cx) else {
            self.pdf_note = Some("Wait for Tinymist, then retry.".into());
            cx.notify();
            return;
        };
        let id = server.server_id();
        self.light = Some(self.project.update(cx, |project, cx| {
            project.register_buffer_with_language_servers(&self.root, cx)
        }));
        self.switch(Mode::Page, win, cx);
        self.project.update(cx, |project, cx| {
            project.stop_language_servers_for_buffers(
                Vec::new(),
                [lsp::LanguageServerSelector::Id(id)].into_iter().collect(),
                cx,
            );
        });
        self.pdf_note = Some("Low RAM · save to update · Live restores Tinymist".into());
        cx.notify();
    }
    pub(super) fn switch(&mut self, mode: Mode, win: &mut Window, cx: &mut Context<Self>) {
        let features = cx.global::<Features>();
        if (mode == Mode::Edit && !features.edit_pdf) || (mode == Mode::Draft && !features.draft) {
            return;
        }
        if mode == self.mode {
            return;
        }
        self.research = Research::default();
        self.export_when_ready = false;
        self.bookmark = self.position(cx);
        if mode == Mode::Page {
            // Preserve the precise scroll anchor for a round trip, but show
            // the same page as the toolbar when only one page fits.
            self.page = self.live.as_ref().map_or_else(
                || self.bookmark.map_or(1, |pos| pos.index as u32 + 1),
                |v| v.read(cx).single_page(),
            );
            self.page_origin = self.page;
        } else if self.mode == Mode::Page && self.page != self.page_origin {
            let zoom = self.bookmark.map_or(1., |b| b.zoom);
            self.bookmark = live_pages::Bookmark::decode(((self.page - 1) as usize, 0., 0., zoom));
        }
        cx.emit(());
        if self.mode == Mode::Page || mode == Mode::Page {
            self.stop(cx);
            if mode != Mode::Page {
                self.resume(cx);
            }
        }
        if mode == Mode::Edit {
            self.page = 1;
        }
        self.clear_live(cx);
        self.mode = mode;
        self.generation = 0;
        self.pdf_note = None;
        self.pdf_pending = false;
        self.failed = false;
        if mode == Mode::Live {
            self.pdf_job = None;
            self.restart(win, cx);
        } else {
            self.notify_status(cx);
            self.sync_task = None;
            self.mapping_reply = None;
            if mode != Mode::Edit
                && let Some(session) = self.session.take()
            {
                session.stop(cx);
            }
            self.compile_pdf(win, false, cx);
        }
        cx.notify();
    }
    pub(super) fn compile_pdf(&mut self, win: &mut Window, force: bool, cx: &mut Context<Self>) {
        if self.mode == Mode::Live {
            return;
        }
        if self.pdf_job.is_some() {
            self.pdf_pending = true;
            return;
        }
        let Some(path) = path_of(&self.root, cx) else {
            return;
        };
        let root = match workspace_root(&self.project, &path, cx) {
            Ok(root) => root,
            Err(e) => {
                self.pdf_note = Some(e.to_string().into());
                cx.notify();
                return;
            }
        };
        let mode = self.mode;
        let page = self.page;
        let mut cache = self.page_cache.take().filter(|_| mode == Mode::Page);
        self.pdf_note = Some("Compiling saved files…".into());
        let owner = Window::window_handle(win);
        let options = compiler_options(&self.project, &path, cx);
        let job = cx.background_executor().spawn(async move {
            let result =
                PrintedOutput::render(mode, &path, &root, &options, force, page, &mut cache).await;
            (path, root, result, cache)
        });
        self.pdf_job = Some(cx.spawn_in(win, async move |this, cx| {
            let (path, root, result, cache) = job.await;
            this.update_in(cx, |p, win, cx| {
                p.pdf_job = None;
                if p.mode == Mode::Live {
                    return;
                }
                if p.pdf_pending
                    || p.mode != mode
                    || p.page != page
                    || path_of(&p.root, cx).as_ref() != Some(&path)
                {
                    p.pdf_pending = false;
                    p.compile_pdf(win, true, cx);
                    return;
                }
                p.page_cache = cache;
                match result {
                    Ok(PrintedOutput::Page(image, index, total)) => {
                        p.failed = false;
                        p.mount_page(image, index, total, cx);
                        p.pdf_note =
                            Some("Low RAM · save to update · Live restores Tinymist".into());
                    }
                    Ok(PrintedOutput::Pdf(artifact, stamp)) => {
                        let file = artifact.path.clone();
                        p.failed = false;
                        let (tx, rx) = smol::channel::bounded(2);
                        let origin = (cx.weak_entity(), owner);
                        let view = cx.new(|cx| {
                            Live::new(
                                None,
                                file,
                                0,
                                None,
                                false,
                                Some(origin),
                                (mode == Mode::Edit).then_some(tx),
                                cx,
                            )
                            .with_output(artifact)
                        });
                        if let Some(pos) = p.position(cx) {
                            view.update(cx, |v, _| v.restore(pos));
                        }
                        p.bookmark = None;
                        p.mount_live(view, cx);
                        if mode == Mode::Edit {
                            p.listen_pdf(rx, path, root, stamp, win, cx);
                        }
                        p.pdf_note = Some(
                            match mode {
                                Mode::Edit if p.root.read(cx).is_dirty() => {
                                    ui::vez_i18n::Message::PdfSavedOnly.text()
                                }
                                Mode::Edit => ui::vez_i18n::text(
                                    "Click text or select a phrase to edit",
                                    "修正する文字をクリックするか、範囲を選択してください",
                                ),
                                Mode::Draft => "Draft · placeholders",
                                _ => "PDF · Ctrl+F",
                            }
                            .into(),
                        );
                    }
                    Err(e) => {
                        p.failed = true;
                        let msg = e.to_string();
                        let hint = if p.live.is_some() || p.raster.is_some() {
                            "Last preview kept"
                        } else {
                            "Preview failed"
                        };
                        p.pdf_note = Some(
                            format!(
                                "{hint} · {}",
                                msg.lines()
                                    .take(3)
                                    .collect::<Vec<_>>()
                                    .join(" ")
                                    .chars()
                                    .take(210)
                                    .collect::<String>()
                            )
                            .into(),
                        );
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }
}
