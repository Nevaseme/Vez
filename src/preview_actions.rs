// SPDX-License-Identifier: GPL-3.0-or-later
#[derive(Clone, PartialEq)]
struct LiveIssue {
    file: PathBuf,
    range: std::ops::Range<language::Point>,
    label: SharedString,
    detail: SharedString,
}

impl Preview {
    fn update_issue(&mut self, changed: Option<&[project::ProjectPath]>, cx: &mut Context<Self>) {
        use language::ToPoint as _;
        let (Some(session), Some(live)) = (&self.session, &self.live) else {
            return;
        };
        let id = session.server.server_id();
        let chapter = self
            .editor
            .upgrade()
            .and_then(|e| source(&e, cx))
            .filter(|b| b != &self.root);
        let project = self.project.read(cx);
        // Keep errors in included chapters visible when the user switches
        // back to the parent file. Only inspect this preview's Tinymist.
        // During normal typing, only the paths reported in this event can
        // introduce a new error. Check older diagnostics on mount/recovery.
        let sweep = changed.is_none() || live.read(cx).has_issue();
        let others = sweep
            .then(|| project.diagnostic_summaries(true, cx))
            .into_iter()
            .flatten()
            .filter(|(_, server, summary)| *server == id && summary.error_count > 0)
            .map(|(path, _, _)| path)
            .chain(changed.unwrap_or_default().iter().cloned())
            .filter_map(|path| project.get_open_buffer(&path, cx))
            .filter(|b| b != &self.root && Some(b) != chapter.as_ref());
        let issue = std::iter::once(self.root.clone())
            .chain(chapter.clone())
            .chain(others)
            .find_map(|buf| {
                let file = path_of(&buf, cx)?;
                let b = buf.read(cx);
                let error = b
                    .buffer_diagnostics(Some(id))
                    .into_iter()
                    .find(|e| e.diagnostic.severity == lsp::DiagnosticSeverity::ERROR)?;
                let start = error.range.start.to_point(b);
                let end = error.range.end.to_point(b);
                // Editor points count UTF-8 bytes. Show a human-readable
                // column, but keep both original endpoints for selection.
                let column: usize = b
                    .text_for_range(language::Point::new(start.row, 0)..start)
                    .map(|chunk| chunk.chars().count())
                    .sum();
                let name = file.file_name()?.to_string_lossy();
                let detail = error.diagnostic.message.as_str();
                let message: String = detail.lines().next()?.chars().take(120).collect();
                let label = format!("{name}:{}:{} · {message}", start.row + 1, column + 1);
                Some(LiveIssue {
                    file,
                    range: start..end,
                    label: label.into(),
                    detail: detail.chars().take(600).collect::<String>().into(),
                })
            });
        let recovered = live.update(cx, |v, cx| v.set_issue(issue, cx));
        if recovered {
            self.schedule_sync(cx);
        }
    }

    fn go_source(&self, file: PathBuf, line: u32, win: &mut Window, cx: &mut Context<Self>) {
        let point = language::Point::new(line, 0);
        self.go_range(file, point..point, win, cx);
    }

    fn go_range(
        &self,
        file: PathBuf,
        range: std::ops::Range<language::Point>,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = self.workspace.upgrade() else {
            return;
        };
        if !file
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("typ"))
            || workspace_root(&self.project, &file, cx).is_err()
        {
            return;
        }
        let Some(path) = self
            .project
            .read(cx)
            .project_path_for_absolute_path(&file, cx)
        else {
            return;
        };
        let editor = self.editor.upgrade().or_else(|| self.root_editor(cx));
        let pane = editor
            .and_then(|ed| ws.read(cx).pane_for_item_id(ed.entity_id()))
            .filter(|pane| ws.read(cx).pane_for_item_id(cx.entity_id()).as_ref() != Some(pane))
            .map(|p| p.downgrade());
        cx.spawn_in(win, async move |_, cx| {
            let item = ws
                .update_in(cx, |ws, win, cx| ws.open_path(path, pane, false, win, cx))?
                .await?;
            if let Some(ed) = item.downcast::<Editor>() {
                cx.update(|win, cx| {
                    ed.update(cx, |ed, cx| {
                        if range.start.row != u32::MAX {
                            let snapshot = ed.display_snapshot(cx);
                            let buf = snapshot.buffer_snapshot();
                            let start = buf
                                .point_to_offset(buf.clip_point(range.start, language::Bias::Left));
                            let end = buf
                                .point_to_offset(buf.clip_point(range.end, language::Bias::Right));
                            ed.change_selections(
                                SelectionEffects::scroll(Autoscroll::center()),
                                win,
                                cx,
                                |s| s.select_ranges(vec![start..end]),
                            );
                        }
                    });
                    win.focus(&ed.focus_handle(cx), cx);
                })?;
            }
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    }

    fn save_preview(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        if self.exporting || self.pdf_job.is_some() || self.failed {
            return;
        }
        if matches!(self.mode, Mode::Pdf | Mode::Edit) {
            self.tool("export-pdf", win, cx);
            return;
        }
        if self.mode != Mode::Live {
            return;
        }
        if self.session.is_none() {
            self.export_when_ready = true;
            return;
        }
        self.save_live(Window::window_handle(win), cx);
    }
    fn save_live(&mut self, window: gpui::AnyWindowHandle, cx: &mut Context<Self>) {
        let Some(path) = path_of(&self.root, cx) else {
            return;
        };
        let Some(folder) = path.parent() else { return };
        if workspace_root(&self.project, &path, cx).is_err() {
            return;
        }
        let Some(server) = self.session.as_ref().map(|s| s.server.clone()) else {
            return;
        };
        let serial = self.generation;
        let workspace = self.workspace.clone();
        let dialog = cx.prompt_for_new_path(
            folder,
            path.with_extension("pdf")
                .file_name()
                .and_then(|s| s.to_str()),
        );
        self.exporting = true;
        cx.notify();
        cx.spawn(async move |owner, cx| {
            let result = async {
                let Some(dest) = dialog.await?? else {
                    return Ok(());
                };
                ensure!(
                    dest.extension()
                        .is_some_and(|s| s.eq_ignore_ascii_case("pdf")),
                    "Use a .pdf filename."
                );
                let current = |p: &Preview, cx: &App| {
                    p.mode == Mode::Live
                        && p.generation == serial
                        && path_of(&p.root, cx).as_ref() == Some(&path)
                };
                ensure!(
                    owner.update(cx, |p, cx| current(p, cx))?,
                    "Document changed. Try saving again."
                );
                // Ask for a fresh export, not the last rendered frame or the search cache.
                let bytes = cx
                    .background_spawn(live_preview::live_pdf(server, path.clone()))
                    .await?;
                ensure!(
                    owner.update(cx, |p, cx| current(p, cx))?,
                    "Document changed. Try saving again."
                );
                let target = dest.clone();
                cx.background_spawn(async move { preview_root::write_pdf(&target, &bytes) })
                    .await?;
                let answer = writing_request("after-pdf", json!({"file":dest})).await?;
                if answer["pdf"].is_string() {
                    window
                        .update(cx, |_, win, cx| {
                            workspace
                                .update(cx, |ws, cx| {
                                    let separate = cx.global::<Features>().pdf_window;
                                    ReadingTab::open(ws, dest, separate, win, cx);
                                })
                                .ok();
                        })
                        .ok();
                }
                anyhow::Ok(())
            }
            .await;
            owner
                .update(cx, |p, cx| {
                    p.exporting = false;
                    if let Err(err) = result
                        && let Some(ws) = p.workspace.upgrade()
                    {
                        ws.update(cx, |w, cx| w.show_error(err, cx));
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }
}
