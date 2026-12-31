// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
#[path = "pdf_save.rs"]
mod pdf_save;
pub(super) struct PdfFile {
    absolute: PathBuf,
    project_path: project::ProjectPath,
    id: Option<project::ProjectEntryId>,
}
impl project::ProjectItem for PdfFile {
    fn try_open(
        project: &Entity<Project>,
        path: &project::ProjectPath,
        cx: &mut App,
    ) -> Option<Task<Result<Entity<Self>>>> {
        let project = project.read(cx);
        if !project.is_local() {
            return None;
        }
        let absolute = project.absolute_path(path, cx)?;
        if !absolute
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
        {
            return None;
        }
        let id = project.entry_for_path(path, cx).map(|entry| entry.id);
        Some(Task::ready(Ok(cx.new(|_| Self {
            absolute,
            project_path: path.clone(),
            id,
        }))))
    }
    fn entry_id(&self, _: &App) -> Option<project::ProjectEntryId> {
        self.id
    }
    fn project_path(&self, _: &App) -> Option<project::ProjectPath> {
        Some(self.project_path.clone())
    }
    fn is_dirty(&self) -> bool {
        false
    }
}
pub(super) struct ReadingTab {
    path: PathBuf,
    model: Option<Entity<PdfFile>>,
    surface: Entity<PdfSurface>,
    focus: FocusHandle,
    moving: bool,
    return_to: Option<gpui::EntityId>,
    floating: Option<gpui::WindowHandle<PdfSurface>>,
}
impl workspace::ProjectItem for ReadingTab {
    type Item = PdfFile;
    fn for_project_item(
        _: Entity<Project>,
        pane: Option<&workspace::pane::Pane>,
        item: Entity<Self::Item>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let path = item.read(cx).absolute.clone();
        let mut tab = Self::new(path, Some(item), cx);
        if cx.global::<Features>().pdf_in_window(false) {
            tab.return_to = pane.and_then(|p| p.active_item()).map(|i| i.item_id());
            let owner = cx.weak_entity();
            cx.defer(move |cx| {
                owner
                    .update(cx, |tab, cx| {
                        if tab.floating.is_none() {
                            tab.toggle(cx);
                        }
                    })
                    .ok();
            });
        }
        tab
    }
}
impl ReadingTab {
    fn new(path: PathBuf, model: Option<Entity<PdfFile>>, cx: &mut Context<Self>) -> Self {
        let owner = cx.weak_entity();
        let surface = cx.new(|cx| PdfSurface::new(path.clone(), owner, cx));
        cx.on_release(|this, cx| {
            this.surface.read(cx).save(cx);
            if let Some(handle) = this.floating.take() {
                cx.defer(move |cx| {
                    handle.update(cx, |_, win, _| win.remove_window()).ok();
                });
            }
        })
        .detach();
        Self {
            path,
            model,
            surface,
            focus: cx.focus_handle(),
            moving: false,
            return_to: None,
            floating: None,
        }
    }
    pub(super) fn open(
        ws: &mut Workspace,
        path: PathBuf,
        separate: bool,
        win: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<Self> {
        let existing = ws
            .items_of_type::<Self>(cx)
            .find(|v| v.read(cx).path == path);
        let item = if let Some(item) = existing {
            if !separate {
                ws.activate_item(&item, true, true, win, cx);
            }
            item
        } else {
            let pane = ws.active_pane().clone();
            let project = ws.project().read(cx);
            let model = project
                .find_project_path(&path, cx)
                .map(|project_path| {
                    let id = project.entry_for_path(&project_path, cx).map(|e| e.id);
                    (project_path, id)
                })
                .map(|(project_path, id)| {
                    cx.new(|_| PdfFile {
                        absolute: path.clone(),
                        project_path,
                        id,
                    })
                });
            let previous = if separate {
                pane.read(cx).active_item().map(|i| i.item_id())
            } else {
                None
            };
            let item = cx.new(|cx| {
                let mut tab = Self::new(path, model, cx);
                tab.return_to = previous;
                tab
            });
            pane.update(cx, |p, cx| {
                p.add_item(Box::new(item.clone()), true, true, None, win, cx)
            });
            item
        };
        item.update(cx, |t, cx| {
            if separate != t.floating.is_some() {
                t.toggle(cx);
            } else if let Some(h) = t.floating {
                h.update(cx, |_, win, _| win.activate_window()).ok();
            }
        });
        item
    }
    // Evidence always opens beside the manuscript in this workspace. A fresh
    // reader learns its page count only after the first render completes.
    pub(super) fn open_evidence(
        ws: &mut Workspace,
        path: PathBuf,
        page: Option<usize>,
        win: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Result<()> {
        let tab = Self::open(ws, path, false, win, cx);
        let surface = tab.read(cx).surface.clone();
        surface.update(cx, |surface, cx| {
            ensure!(!surface.busy, "PDF is busy");
            if surface.stamp != PdfSurface::stamp(&surface.path) {
                surface.command("reload", cx);
            }
            let Some(page) = page else { return Ok(()) };
            surface.view.update(cx, |view, cx| {
                if view.bar().1 == 1 {
                    let pos = live_pages::Bookmark::decode((
                        page.saturating_sub(1),
                        0.,
                        0.,
                        view.position().zoom,
                    ))
                    .context("Invalid PDF page")?;
                    view.restore(pos);
                }
                view.go_to_page(page, cx);
                Ok(())
            })
        })
    }
    pub(super) fn temporary<T: 'static>(
        ws: &mut Workspace,
        path: PathBuf,
        guard: T,
        win: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let item = Self::open(ws, path, cx.global::<Features>().pdf_window, win, cx);
        item.update(cx, |_, cx| cx.on_release(move |_, _| drop(guard)).detach());
    }
    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.moving {
            return;
        }
        if let Some(handle) = self.floating.take() {
            cx.defer(move |cx| {
                handle.update(cx, |_, win, _| win.remove_window()).ok();
            });
            self.surface.update(cx, |s, cx| {
                s.separate = false;
                cx.notify();
            });
            cx.notify();
            return;
        }
        self.moving = true;
        cx.notify();
        let owner = cx.weak_entity();
        let title = self
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let surface = self.surface.clone();
        let options = writing_picker::window_options(false, cx);
        let task = cx.open_window(options, move |win, cx| {
            win.set_window_title(&title);
            win.on_window_should_close(cx, move |_, cx| {
                owner
                    .update(cx, |t, cx| {
                        t.floating = None;
                        t.surface.update(cx, |s, cx| {
                            s.separate = false;
                            cx.notify();
                        });
                        cx.notify();
                    })
                    .ok();
                true
            });
            surface
        });
        cx.spawn(async move |this, cx| {
            let handle = task.await.log_err();
            if this.upgrade().is_none() {
                if let Some(h) = handle {
                    h.update(cx, |_, win, _| win.remove_window()).ok();
                }
                return;
            }
            this.update(cx, |t, cx| {
                t.moving = false;
                t.floating = handle.filter(|h| {
                    h.update(cx, |s, win, cx| {
                        s.separate = true;
                        win.focus(&s.focus, cx);
                        cx.notify();
                    })
                    .is_ok()
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
impl EventEmitter<()> for ReadingTab {}
impl Focusable for ReadingTab {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.floating.is_some() {
            self.focus.clone()
        } else {
            self.surface.read(cx).focus.clone()
        }
    }
}
impl Item for ReadingTab {
    type Event = ();
    fn added_to_workspace(
        &mut self,
        workspace: &mut Workspace,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(previous) = self.return_to.take() else {
            return;
        };
        let id = cx.entity_id();
        let panes = workspace.panes().to_vec();
        // Keep the manuscript visible when the PDF opens on another monitor.
        win.defer(cx, move |win, cx| {
            for pane in panes {
                if pane
                    .read(cx)
                    .active_item()
                    .is_some_and(|item| item.item_id() == id)
                {
                    pane.update(cx, |pane, cx| {
                        pane.unpreview_item_if_preview(id);
                        let index = pane.items().position(|item| item.item_id() == previous);
                        if let Some(index) = index {
                            pane.activate_item(index, false, true, win, cx);
                        }
                    });
                    break;
                }
            }
        });
    }
    fn tab_content_text(&self, _: usize, _: &App) -> SharedString {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
            .into()
    }
    fn for_each_project_item(
        &self,
        cx: &App,
        f: &mut dyn FnMut(gpui::EntityId, &dyn project::ProjectItem),
    ) {
        if let Some(model) = &self.model {
            f(model.entity_id(), model.read(cx));
        }
    }
    fn buffer_kind(&self, _: &App) -> workspace::item::ItemBufferKind {
        workspace::item::ItemBufferKind::Singleton
    }
    fn deactivated(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.floating.is_none() && !self.moving {
            self.surface.read(cx).save(cx);
            let view = self.surface.read(cx).view.clone();
            view.update(cx, |v, _| v.hide());
        }
    }
}
impl Render for ReadingTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.floating.is_none() && !self.moving {
            return self.surface.clone().into_any_element();
        }
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .track_focus(&self.focus)
            .child(
                Button::new("pdf-dock", ui::vez_i18n::label("Return to tab"))
                    .disabled(self.moving)
                    .on_click(cx.listener(|t, _, _, cx| t.toggle(cx))),
            )
            .into_any_element()
    }
}

struct PdfSurface {
    owner: WeakEntity<ReadingTab>,
    path: PathBuf,
    view: Entity<Live>,
    focus: FocusHandle,
    separate: bool,
    busy: bool,
    stamp: Option<(u64, u128)>,
    owner_id: String,
    embedded_pages: Vec<usize>,
    bar: (usize, usize, u32, bool, bool),
    observer: Subscription,
}
impl PdfSurface {
    fn state(path: &std::path::Path) -> Option<PathBuf> {
        use std::hash::{Hash, Hasher};
        let mut hash = std::hash::DefaultHasher::new();
        path.hash(&mut hash);
        let data = writing_data().ok()?;
        Some(
            data.join("reading")
                .join(format!("{:016x}.json", hash.finish())),
        )
    }
    fn stamp(path: &std::path::Path) -> Option<(u64, u128)> {
        pdf_save::stamp(path)
    }
    fn state_for(path: &std::path::Path, stamp: Option<(u64, u128)>) -> Option<PathBuf> {
        let (len, time) = stamp?;
        Some(Self::state(path)?.with_extension(format!("{len}-{time}.json")))
    }
    fn load(
        path: &std::path::Path,
        stamp: Option<(u64, u128)>,
        cx: &mut Context<Self>,
    ) -> (Entity<Live>, Subscription, String, Vec<usize>) {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let mut owner_id = format!("{:032x}", nonce ^ ((std::process::id() as u128) << 96));
        let mut embedded_pages = Vec::new();
        let view = cx.new(|cx| {
            let mut v = Live::new(None, path.to_owned(), 0, None, false, None, None, cx);
            if let Some(file) = Self::state_for(path, stamp)
                .filter(|p| p.exists())
                .or_else(|| Self::state(path))
                && file.metadata().is_ok_and(|m| m.len() <= 4 * 1024 * 1024)
                && let Ok(data) = std::fs::read(&file)
                && let Ok(value) = serde_json::from_slice::<Value>(&data)
            {
                if let Some(pos) = serde_json::from_value(value["position"].clone())
                    .ok()
                    .and_then(live_pages::Bookmark::decode)
                {
                    v.restore(pos);
                }
                if stamp.is_some()
                    && value["stamp"] == json!(stamp)
                    && let Ok(notes) = serde_json::from_value::<Vec<(usize, usize, usize, String)>>(
                        value["notes"].clone(),
                    )
                {
                    if let Some(id) = value["owner"]
                        .as_str()
                        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    {
                        owner_id = id.to_owned();
                        embedded_pages =
                            serde_json::from_value(value["embedded"].clone()).unwrap_or_default();
                    }
                    *v.notes_mut() = notes
                        .into_iter()
                        .filter(|&(p, a, b, _)| p < usize::MAX && a < b)
                        .take(512)
                        .collect();
                }
            }
            v
        });
        let observer = cx.observe(&view, |s, v, cx| {
            let bar = v.read(cx).bar();
            if s.bar != bar {
                s.bar = bar;
                cx.notify();
            }
        });
        (view, observer, owner_id, embedded_pages)
    }
    fn new(path: PathBuf, owner: WeakEntity<ReadingTab>, cx: &mut Context<Self>) -> Self {
        let stamp = Self::stamp(&path);
        let (view, observer, owner_id, embedded_pages) = Self::load(&path, stamp, cx);
        let bar = view.read(cx).bar();
        Self {
            path,
            owner,
            view,
            focus: cx.focus_handle(),
            separate: false,
            busy: false,
            stamp,
            owner_id,
            embedded_pages,
            bar,
            observer,
        }
    }
    fn save(&self, cx: &App) {
        let Some(file) = Self::state_for(&self.path, self.stamp) else {
            return;
        };
        let v = self.view.read(cx);
        let data = json!({"stamp":self.stamp,"position":v.position().encode(),"notes":v.notes(),"owner":self.owner_id,"embedded":self.embedded_pages});
        let result: Result<()> = (|| {
            std::fs::create_dir_all(file.parent().context("Missing reader directory")?)?;
            preview_root::replace_file(&file, |out| {
                use std::io::Write;
                let mut writer = std::io::BufWriter::new(out);
                serde_json::to_writer(&mut writer, &data)?;
                writer.flush()?;
                Ok(())
            })
        })();
        result.log_err();
    }
    // Build the navigation controls only while the menu is open.
    fn page_menu(&self, cx: &Context<Self>) -> gpui::AnyElement {
        use ui::{ContextMenu, PopoverMenu, vez_i18n::text};
        let owner = cx.weak_entity();
        PopoverMenu::new("pdf-pages")
            .trigger(Button::new("pdf-page-menu", ui::vez_i18n::label("Pages")).disabled(self.busy))
            .menu(move |win, cx| {
                let surface = owner.upgrade()?;
                let view = surface.read(cx).view.clone();
                let weak = owner.clone();
                Some(ContextMenu::build(win, cx, move |menu, _, cx| {
                    let target = weak.clone();
                    let mut menu = menu.entry(
                        text("Go to page", "ページを指定"),
                        None,
                        move |_, cx| {
                            target.update(cx, |s, cx| s.command("goto", cx)).ok();
                        },
                    );
                    if has_windows_tools() {
                        let advanced = weak.clone();
                        menu = menu.entry(
                            text(
                                "Thumbnails and bookmarks… (Windows)",
                                "縮小表示としおり…（Windows）",
                            ),
                            None,
                            move |_, cx| {
                                advanced.update(cx, |s, cx| s.command("browse", cx)).ok();
                            },
                        );
                    }
                    for (index, note) in view.read(cx).notes().iter().enumerate() {
                        let page = note.0 + 1;
                        let title: String = note.3.chars().take(48).collect();
                        let label = format!("{} · {page}  {title}", text("Page", "ページ"));
                        let target = view.downgrade();
                        menu = menu.entry(label.clone(), None, move |_, cx| {
                            target.update(cx, |v, cx| v.go_to_page(page, cx)).ok();
                        });
                        let target = weak.clone();
                        let snapshot = (*note).clone();
                        let id = view.entity_id();
                        let remove = text("Remove highlight", "ハイライトを削除");
                        menu = menu.entry(format!("{remove} · {label}"), None, move |_, cx| {
                            target
                                .update(cx, |s, cx| {
                                    if s.busy
                                        || s.view.entity_id() != id
                                        || s.view.read(cx).notes().get(index) != Some(&snapshot)
                                    {
                                        return;
                                    }
                                    s.view.update(cx, |v, cx| {
                                        v.notes_mut().remove(index);
                                        cx.notify();
                                    });
                                    s.save(cx);
                                    cx.notify();
                                })
                                .ok();
                        });
                    }
                    menu
                }))
            })
            .into_any_element()
    }

    fn save_annotations(&mut self, direct: bool, win: &mut Window, cx: &mut Context<Self>) {
        use ui::vez_i18n::text as tr;
        if self.busy {
            return;
        }
        let marks = self.view.read(cx).notes().to_vec();
        if marks.is_empty() && self.embedded_pages.is_empty() {
            self.view.update(cx, |v, cx| {
                v.message(ui::vez_i18n::label("Add a highlight first").into(), cx)
            });
            return;
        }
        let source = self.path.clone();
        let confirm = direct.then(|| {
            let note = format!("{}\n{}", tr(
                "Anyone receiving the PDF will see your notes. The original will be kept beside it as a .bak file.",
                "共有相手にも注釈が見えます。元の PDF は同じフォルダーに .bak として残します。"
            ),source.display());
            win.prompt(gpui::PromptLevel::Warning,
                tr("Embed annotations in this PDF?", "この PDF に注釈を埋め込みますか？"),
                Some(&note), &[tr("Save", "保存"),tr("Cancel","キャンセル")],cx)
        });
        let (expected, owner, previous) = (
            self.stamp,
            self.owner_id.clone(),
            self.embedded_pages.clone(),
        );
        self.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result: Result<Option<pdf_save::Receipt>> = async {
                let copy = if let Some(answer) = confirm {
                    if answer.await.ok() != Some(0) {
                        return Ok(None);
                    }
                    None
                } else {
                    let parent = source.parent().context("Missing PDF directory")?;
                    let mut name = source.file_stem().unwrap_or_default().to_os_string();
                    name.push("-annotated.pdf");
                    let Some(dest) = cx
                        .update(|cx| cx.prompt_for_new_path(parent, name.to_str()))
                        .await??
                    else {
                        return Ok(None);
                    };
                    Some(dest)
                };
                let stamp = expected.context("Reload the PDF before saving.")?;
                let worker = preview_platform::helper("vez-pdf")?;
                ensure!(this.upgrade().is_some(), "PDF reader closed");
                cx.background_spawn(async move {
                    let payload = json!({"owner":owner,"previous":previous,"marks":marks});
                    pdf_save::save(&worker, &source, copy.as_deref(), stamp, payload)
                        .await
                        .map(Some)
                })
                .await
            }
            .await;
            this.update(cx, |s, cx| {
                s.busy = false;
                cx.notify();
                let message = match result {
                    Ok(None) => return,
                    Err(error) => error.to_string(),
                    Ok(Some(receipt)) => {
                        if let Some(path) = receipt.backup {
                            if Self::stamp(&s.path) != Some(receipt.stamp) {
                                tr(
                                    "PDF changed. Reload the file.",
                                    "PDF が変わりました。再読み込みしてください。",
                                )
                                .to_owned()
                            } else {
                                s.stamp = Some(receipt.stamp);
                                s.embedded_pages =
                                    s.view.read(cx).notes().iter().map(|m| m.0).collect();
                                s.save(cx);
                                format!(
                                    "{}  {}",
                                    tr("Original PDF backup", "元の PDF のバックアップ"),
                                    path.display()
                                )
                            }
                        } else {
                            ui::vez_i18n::label("Annotations saved").to_owned()
                        }
                    }
                };
                s.view.update(cx, |v, cx| v.message(message, cx));
            })
            .ok();
        })
        .detach();
    }

    fn dialog(&mut self, mode: &'static str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let v = self.view.read(cx);
        let selected = v.selected_span();
        if mode == "pdf-note" && selected.is_none() {
            self.view.update(cx, |v, cx| {
                v.message(ui::vez_i18n::label("Select PDF text first").into(), cx)
            });
            return;
        }
        let payload = if mode == "pdf-note" {
            Value::Null
        } else {
            let pages: Vec<_> = v.notes().iter().map(|n| n.0 + 1).collect();
            let notes: Vec<_> = v
                .notes()
                .iter()
                .map(|n| format!("{}  ·  {}", n.0 + 1, n.3))
                .collect();
            json!({"file":self.path,"page":v.bar().0,"notes":notes,"pages":pages,"japanese":ui::vez_i18n::enabled()})
        };
        self.busy = true;
        cx.spawn(async move |this, cx| {
            let reply = if mode == "pdf-note" {
                writing_picker::Input::Note
                    .ask(String::new(), cx)
                    .await
                    .map(|note| json!({"note":note}))
            } else {
                #[cfg(windows)]
                {
                    windows_tools::request(mode, payload).await
                }
                #[cfg(not(windows))]
                {
                    let _ = payload;
                    Err(anyhow::anyhow!(
                        "{}",
                        ui::vez_i18n::Message::WindowsPdf.text()
                    ))
                }
            };
            this.update(cx, |s, cx| {
                s.busy = false;
                s.view.update(cx, |v, cx| match reply {
                    Err(e) => v.message(e.to_string(), cx),
                    Ok(r) => {
                        if let Some(n) = r["page"].as_u64() {
                            v.go_to_page(n as usize, cx);
                        }
                        if let Some(i) = r["remove"].as_u64()
                            && i < v.notes().len() as u64
                        {
                            v.notes_mut().remove(i as usize);
                        }
                        if let Some(text) = r["note"].as_str()
                            && let Some((p, a, b)) = selected
                        {
                            if v.notes().len() < 512 {
                                v.notes_mut().push((p, a, b, text.to_owned()));
                            } else {
                                v.message("Highlight limit reached (512)".into(), cx);
                            }
                        }
                        cx.notify();
                    }
                });
                s.save(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    fn command(&mut self, key: &str, cx: &mut Context<Self>) {
        match key {
            "window" => {
                let owner = self.owner.clone();
                cx.defer(move |cx| {
                    owner.update(cx, |t, cx| t.toggle(cx)).ok();
                });
            }
            "reload" if !self.busy => {
                self.save(cx);
                self.stamp = Self::stamp(&self.path);
                (self.view, self.observer, self.owner_id, self.embedded_pages) =
                    Self::load(&self.path, self.stamp, cx);
                self.bar = self.view.read(cx).bar();
                cx.notify();
            }
            "reload" => {}
            "browse" => self.dialog("pdf-navigate", cx),
            "note" => self.dialog("pdf-note", cx),
            _ => self.view.update(cx, |v, cx| match key {
                "find" => v.find(cx),
                "goto" => v.enter_page(cx),
                "prev" => v.go_to_page(v.bar().0.saturating_sub(1), cx),
                "next" => v.go_to_page(v.bar().0 + 1, cx),
                "back" | "forward" => v.travel(key == "forward", cx),
                _ => v.fit(key, cx),
            }),
        }
    }
}
impl Render for PdfSurface {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (page, total, percent, back, forward) = self.view.read(cx).bar();
        let mut bar = h_flex().w_full().flex_wrap().px_2().gap_1();
        for (key, text, disabled) in [
            ("back", "←", !back),
            ("forward", "→", !forward),
            ("browse", "Pages", self.busy),
            ("prev", "‹", page <= 1),
            ("goto", "", false),
            ("next", "›", page >= total),
            ("out", "−", false),
            ("actual", "", false),
            ("in", "+", false),
            ("width", "Fit width", false),
            ("page", "Fit page", false),
            ("find", "Find", false),
            ("note", "Highlight", self.busy),
            ("copy-notes", "Save annotated copy…", self.busy),
            ("embed-notes", "Save notes to PDF…", self.busy),
            ("reload", "Reload", self.busy),
            (
                "window",
                if self.separate {
                    "Return to tab"
                } else {
                    "Open in separate window"
                },
                false,
            ),
        ] {
            if key == "browse" {
                bar = bar.child(self.page_menu(cx));
                continue;
            }
            let label: SharedString = match key {
                "goto" => format!("{page} / {total}").into(),
                "actual" => format!("{percent}%").into(),
                _ => ui::vez_i18n::label(text).into(),
            };
            bar = bar.child(
                Button::new(key, label)
                    .disabled(disabled)
                    .on_click(cx.listener(move |s, _, win, cx| match key {
                        "copy-notes" => s.save_annotations(false, win, cx),
                        "embed-notes" => s.save_annotations(true, win, cx),
                        _ => s.command(key, cx),
                    })),
            );
        }
        v_flex()
            .size_full()
            .bg(cx.theme().colors().editor_background)
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|s, e: &gpui::KeyDownEvent, _, cx| {
                let k = &e.keystroke;
                if !k.modifiers.control {
                    return;
                }
                let action = match k.key.as_str() {
                    "f" => "find",
                    "g" => "goto",
                    "0" => "actual",
                    "=" | "+" => "in",
                    "-" => "out",
                    _ => return,
                };
                s.command(action, cx);
                cx.stop_propagation();
            }))
            .child(bar)
            .child(self.view.clone())
    }
}
