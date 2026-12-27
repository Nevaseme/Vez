// SPDX-License-Identifier: GPL-3.0-or-later
use editor::{SelectionEffects, scroll::Autoscroll};
use project::trusted_worktrees::TrustedWorktrees;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Live,
    Pdf,
    Edit,
    Draft,
    Page,
}

fn workspace_root(
    project: &Entity<Project>,
    path: &std::path::Path,
    cx: &mut App,
) -> Result<PathBuf> {
    let (tree, _) = project
        .read(cx)
        .find_worktree(path, cx)
        .context("Open the document in a local workspace")?;
    let id = tree.read(cx).id();
    let store = project.read(cx).worktree_store();
    let trusted = TrustedWorktrees::try_get_global(cx)
        .is_some_and(|t| t.update(cx, |t, cx| t.can_trust(&store, id, cx)));
    ensure!(trusted, "Trust the project before using Typst tools.");
    if tree.read(cx).is_single_file() {
        Ok(path
            .parent()
            .context("Missing source directory")?
            .to_owned())
    } else {
        Ok(tree.read(cx).abs_path().to_path_buf())
    }
}

async fn run_tool(
    kind: &str,
    file: &std::path::Path,
    root: &std::path::Path,
    force: bool,
) -> Result<String> {
    let exe = application_dir()?.join("TypstTools.exe");
    ensure!(
        exe.is_file(),
        "TypstTools.exe is missing. Reinstall Zed Typst."
    );
    let output = util::command::new_command(&exe)
        .current_dir(exe.parent().context("Missing app directory")?)
        .arg(kind)
        .arg(file)
        .arg(root)
        .arg(if force { "refresh" } else { "cached" })
        .kill_on_drop(true)
        .output()
        .await?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8(output.stdout)?
        .trim_start_matches('\u{feff}')
        .to_string())
}

fn run_editor_tool(
    ws: &mut Workspace,
    editor: Entity<Editor>,
    kind: &'static str,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    // The root can be an inferred file without a visible editor tab.
    let active_root = matches!(kind, "outline" | "export-pdf")
        .then(|| {
            ws.items_of_type::<Preview>(cx)
                .next()
                .map(|v| v.read(cx).root.clone())
        })
        .flatten();
    let Some(buffer) = active_root.or_else(|| source(&editor, cx)) else {
        return;
    };
    let Some(path) = path_of(&buffer, cx) else {
        return;
    };
    let root = match workspace_root(ws.project(), &path, cx) {
        Ok(r) => r,
        Err(err) => {
            ws.show_error(err, cx);
            return;
        }
    };
    let selection = editor.read(cx).selections.newest_anchor().clone();
    let version = buffer.read(cx).version();
    let editor = editor.downgrade();
    cx.spawn_in(window, async move |ws, cx| {
        let result = run_tool(kind, &path, &root, false).await;
        let text = match result {
            Err(err) => {
                ws.update(cx, |ws, cx| ws.show_error(err, cx)).ok();
                return Ok(());
            }
            Ok(t) if t.is_empty() => return Ok(()),
            Ok(t) => t,
        };
        if kind == "outline" {
            let (name, line): (PathBuf, u32) = serde_json::from_str(&text)?;
            ensure!(
                name.starts_with(&root)
                    && name
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("typ")),
                "Unexpected outline target"
            );
            let item = ws
                .update_in(cx, |ws, win, cx| {
                    ws.open_abs_path(name, Default::default(), win, cx)
                })?
                .await?;
            cx.update(|win, cx| {
                if let Some(ed) = item.downcast::<Editor>() {
                    ed.update(cx, |ed, cx| {
                        let snapshot = ed.display_snapshot(cx);
                        let buf = snapshot.buffer_snapshot();
                        let row = line.min(buf.max_point().row);
                        let at = buf.point_to_offset(language::Point::new(row, 0));
                        ed.change_selections(
                            SelectionEffects::scroll(Autoscroll::center()),
                            win,
                            cx,
                            |s| s.select_ranges(vec![at..at]),
                        );
                        win.focus(&ed.focus_handle(cx), cx);
                    });
                }
            })?;
            return Ok(());
        }
        ws.update_in(cx, |ws, win, cx| {
            if let Some(ed) = editor.upgrade()
                && source(&ed, cx).as_ref() == Some(&buffer)
                && buffer.read(cx).version() == version
                && ed.read(cx).selections.newest_anchor() == &selection
                && ed.read(cx).selections.count() == 1
                && ws
                    .active_item(cx)
                    .is_some_and(|item| item.item_id() == ed.entity_id())
            {
                ed.update(cx, |ed, cx| ed.insert(&text, win, cx));
                win.activate_window();
                win.focus(&ed.focus_handle(cx), cx);
            } else {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                ws.show_error(
                    anyhow::anyhow!("Source or selection changed. Copied Typst to clipboard."),
                    cx,
                );
            }
        })?;
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

fn update_edit_command(cx: &mut App) {
    let action = [std::any::TypeId::of::<EditPdf>()];
    let enabled = cx.global::<Features>().edit_pdf;
    let filter = command_palette_hooks::CommandPaletteFilter::global_mut(cx);
    if enabled {
        filter.show_action_types(&action);
    } else {
        filter.hide_action_types(&action);
    }
}

fn tools_init(cx: &mut App) {
    cx.observe_new(|ws: &mut Workspace, window, _cx| {
        if window.is_none() {
            return;
        }
        macro_rules! tool {
            ($name:ty,$kind:literal) => {
                ws.register_action(|ws, _: &$name, win, cx| {
                    let editor = if $kind == "outline" {
                        ws.items_of_type::<Preview>(cx).next().and_then(|v| {
                            let root = &v.read(cx).root;
                            ws.items_of_type::<Editor>(cx)
                                .find(|ed| source(ed, cx).as_ref() == Some(root))
                        })
                    } else {
                        None
                    };
                    if let Some(editor) = editor.or_else(|| {
                        ws.item_for_action(win, cx)
                            .and_then(|item| item.act_as::<Editor>(cx))
                    }) {
                        run_editor_tool(ws, editor, $kind, win, cx);
                    }
                });
            };
        }
        tool!(InsertTable, "table");
        tool!(OptimizeImage, "image");
        tool!(DocumentOutline, "outline");
        macro_rules! preview_action {
            ($name:ty,$call:expr $(,$feature:ident)?) => {
                ws.register_action(|ws, _: &$name, win, cx| {
                    $(if !cx.global::<Features>().$feature { return; })?
                    if ws.items_of_type::<Preview>(cx).next().is_none()
                        && let Some(editor) = ws
                            .item_for_action(win, cx)
                            .and_then(|item| item.act_as::<Editor>(cx))
                    {
                        let Some(file) = source(&editor, cx) else {
                            return;
                        };
                        if discover_root(
                            ws,
                            editor.clone(),
                            file.clone(),
                            win,
                            cx,
                            Some($call),
                            false,
                        ) {
                            return;
                        }
                        open_document(ws, editor, file, win, cx);
                    }
                    let current = ws.items_of_type::<Preview>(cx).next();
                    if let Some(v) = current {
                        ws.activate_item(&v, false, false, win, cx);
                        v.update(cx, |v, cx| ($call)(v, win, cx));
                    }
                });
            };
        }
        preview_action!(TogglePreviewWindow, Preview::float);
        preview_action!(SavePreviewPdf, Preview::save_preview);
        preview_action!(ReferenceList, |v: &mut Preview, _, c| v
            .research_open(false, c));
        preview_action!(CheckDocument, |v: &mut Preview, _, c| v
            .research_open(true, c));
        preview_action!(RevealInPreview, |v: &mut Preview, _, cx| v
            .sync_cursor(CursorSync::Reveal, cx));
        preview_action!(PreviewPdf, |v: &mut Preview, w, c| v.switch(
            Mode::Pdf,
            w,
            c
        ));
        preview_action!(
            EditPdf,
            |v: &mut Preview, w, c| v.switch(Mode::Edit, w, c),
            edit_pdf
        );
        preview_action!(PreviewDraft, |v: &mut Preview, w, c| v.switch(
            Mode::Draft,
            w,
            c
        ));
        preview_action!(ToggleLowMemory, Preview::toggle_light);
    })
    .detach();
}

enum PrintedOutput {
    Pdf(PathBuf, String),
    Page(PathBuf, u32, u32),
}
struct PrintedPage(PathBuf);
impl Render for PrintedPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .image_cache(gpui::retain_all("printed-page"))
            .id("typst-page")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .child(gpui::img(self.0.clone()).w_full().h_auto())
    }
}

struct Floating {
    live: Option<Entity<Live>>,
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
    fn clear_page(&mut self, cx: &mut App) {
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
    fn mount_page(&mut self, file: PathBuf, index: u32, total: u32, cx: &mut Context<Self>) {
        self.page = index;
        self.pages = total;
        let page = cx.new(|_| PrintedPage(file));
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
    fn mount_live(&mut self, view: Entity<Live>, cx: &mut Context<Self>) {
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

    fn float(&mut self, _win: &mut Window, cx: &mut Context<Self>) {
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
        let task = cx.open_window(gpui::WindowOptions::default(), move |win, cx| {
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

    fn root_editor(&self, cx: &App) -> Option<Entity<Editor>> {
        self.workspace
            .upgrade()?
            .read(cx)
            .items_of_type::<Editor>(cx)
            .find(|e| source(e, cx).as_ref() == Some(&self.root))
    }
    fn tool(&mut self, kind: &'static str, win: &mut Window, cx: &mut Context<Self>) {
        if matches!(kind, "refs" | "check") {
            self.research_open(kind == "check", cx);
            return;
        }
        if kind == "choose" {
            if let (Some(ws), Some(ed)) = (self.workspace.upgrade(), self.editor.upgrade())
                && let Some(file) = source(&ed, cx)
            {
                cx.defer_in(win, move |_, win, cx| {
                    ws.update(cx, |ws, cx| choose_document(ws, ed, file, win, cx))
                });
            }
            return;
        }
        let editor = if matches!(kind, "outline" | "export-pdf") {
            self.root_editor(cx).or_else(|| self.editor.upgrade())
        } else {
            self.editor.upgrade()
        };
        if let (Some(ws), Some(editor)) = (self.workspace.upgrade(), editor) {
            win.focus(&editor.focus_handle(cx), cx);
            cx.defer_in(win, move |_, win, cx| {
                ws.update(cx, |ws, cx| run_editor_tool(ws, editor, kind, win, cx))
            });
        }
    }
    fn tools(&self, cx: &Context<Self>) -> impl IntoElement {
        use ui::{ContextMenu, IconButton, IconName, PopoverMenu, Tooltip};
        let mut row = h_flex().flex_wrap().w_full().px_2().py_1().gap_1();
        let owner = cx.weak_entity();
        let features = *cx.global::<Features>();
        let mode = self.mode;
        let low = self.light.is_some();
        let compact = self.live.as_ref().is_some_and(|v| v.read(cx).compact());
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
                    Button::new("choose-mode", label)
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
                            menu = menu.entry(title, None, move |win, cx| {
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
                if compact {
                    continue;
                }
                row = row.child(
                    IconButton::new(id, icon)
                        .disabled(!enabled)
                        .tooltip(Tooltip::text(title))
                        .on_click(cx.listener(move |p, _, _, cx| {
                            if let Some(v) = &p.live {
                                v.update(cx, |v, cx| v.travel(next, cx));
                            }
                        })),
                );
            }
            row = row.child(
                Button::new("typst-page-number", format!("{page} / {total}"))
                    .tooltip(Tooltip::text("Go to page (Ctrl+G)"))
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
                        .tooltip(Tooltip::text("Zoom out"))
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
                                menu = menu.entry(title, None, move |_, cx| {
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
                        .tooltip(Tooltip::text("Zoom in"))
                        .on_click(cx.listener(|p, _, _, cx| p.zoom(1, cx))),
                );
            }
            if mode == Mode::Live {
                row = row.child(
                    Button::new("follow", "Follow")
                        .toggle_state(self.follow)
                        .tooltip(Tooltip::text("Follow the source cursor"))
                        .on_click(cx.listener(|p, _, _, cx| p.toggle(cx))),
                );
                if !self.follow {
                    row = row.child(
                        IconButton::new("reveal", IconName::Crosshair)
                            .tooltip(Tooltip::text("Show cursor once"))
                            .on_click(
                                cx.listener(|p, _, _, cx| p.sync_cursor(CursorSync::Reveal, cx)),
                            ),
                    );
                }
            }
            row = row.child(
                IconButton::new("find", IconName::MagnifyingGlass)
                    .tooltip(Tooltip::text("Find (Ctrl+F)"))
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
                            "Saving…"
                        } else {
                            "Save PDF"
                        },
                    )
                    .tooltip(Tooltip::text(if mode == Mode::Live {
                        "Export including unsaved edits"
                    } else {
                        "Export saved source files"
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
                Button::new("retry", "Retry").on_click(cx.listener(|p, _, w, cx| p.restart(w, cx))),
            );
        }
        let owner = cx.weak_entity();
        let floating = self.floating.is_some();
        if floating {
            row = row.child(
                Button::new("dock", "Dock").on_click(cx.listener(|p, _, w, cx| p.float(w, cx))),
            );
        }
        row.child(
            PopoverMenu::new("preview-tools")
                .trigger_with_tooltip(
                    IconButton::new("tools", IconName::Ellipsis),
                    Tooltip::text("Tools"),
                )
                .anchor(gpui::Anchor::TopRight)
                .menu(move |w, c| {
                    let owner = owner.clone();
                    Some(ContextMenu::build(w, c, move |mut menu, _, _| {
                        if compact {
                            if matches!(mode, Mode::Live | Mode::Pdf | Mode::Edit) {
                                let t = owner.clone();
                                menu = menu.entry("Save PDF", None, move |w, c| {
                                    t.update(c, |p, c| p.save_preview(w, c)).ok();
                                });
                            }
                            for (name, next) in [("Back", false), ("Forward", true)] {
                                let t = owner.clone();
                                menu = menu.entry(name, None, move |_, c| {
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
                                    "Dock"
                                } else {
                                    "Open in separate window"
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
                            ("image", "Insert image"),
                        ] {
                            let target = owner.clone();
                            menu = menu.entry(title, None, move |w, c| {
                                target.update(c, |p, c| p.tool(kind, w, c)).ok();
                            });
                        }
                        menu.separator().entry("Refresh", None, move |w, c| {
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
    fn resume(&mut self, cx: &mut App) {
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
    fn toggle_light(&mut self, win: &mut Window, cx: &mut Context<Self>) {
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
    fn switch(&mut self, mode: Mode, win: &mut Window, cx: &mut Context<Self>) {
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
    fn compile_pdf(&mut self, win: &mut Window, force: bool, cx: &mut Context<Self>) {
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
        let kind = match mode {
            Mode::Edit => "edit-pdf".to_owned(),
            Mode::Draft => "draft".to_owned(),
            Mode::Page => format!("page-{page}"),
            _ => "pdf".to_owned(),
        };
        self.pdf_note = Some("Compiling saved files…".into());
        let owner = Window::window_handle(win);
        self.pdf_job = Some(cx.spawn_in(win, async move |this, cx| {
            let result = run_tool(&kind, &path, &root, force).await;
            let skip = this
                .update_in(cx, |p, win, cx| {
                    if p.mode == Mode::Live {
                        return true;
                    }
                    if p.pdf_pending
                        || p.mode != mode
                        || p.page != page
                        || path_of(&p.root, cx).as_ref() != Some(&path)
                    {
                        p.pdf_pending = false;
                        p.pdf_job = None;
                        p.compile_pdf(win, true, cx);
                        return true;
                    }
                    false
                })
                .unwrap_or(true);
            if skip {
                return;
            }
            let result = result.and_then(|out| {
                if mode == Mode::Page {
                    let (file, index, total): (PathBuf, u32, u32) = serde_json::from_str(&out)?;
                    ensure!(
                        file.is_absolute()
                            && file.extension().is_some_and(|t| t == "png")
                            && index > 0
                            && index <= total,
                        "Invalid preview page"
                    );
                    return Ok(PrintedOutput::Page(file, index, total));
                }
                let (file, stamp): (PathBuf, String) = if mode == Mode::Edit {
                    serde_json::from_str(&out)?
                } else {
                    (PathBuf::from(out.trim()), String::new())
                };
                ensure!(
                    file.is_absolute() && file.extension().is_some_and(|t| t == "pdf"),
                    "Invalid PDF output"
                );
                Ok(PrintedOutput::Pdf(file, stamp))
            });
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
                match result {
                    Ok(PrintedOutput::Page(file, index, total)) => {
                        p.failed = false;
                        p.mount_page(file, index, total, cx);
                        p.pdf_note =
                            Some("Low RAM · save to update · Live restores Tinymist".into());
                    }
                    Ok(PrintedOutput::Pdf(file, stamp)) => {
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
                                origin,
                                (mode == Mode::Edit).then_some(tx),
                                cx,
                            )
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
                                Mode::Edit => "Click text or select a phrase to edit",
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
