// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use editor::{SelectionEffects, scroll::Autoscroll};

use ui::vez_i18n::text as message;

struct PdfSession {
    owner: WeakEntity<Preview>,
    surface: WeakEntity<Live>,
    path: PathBuf,
    root: PathBuf,
    stamp: String,
    awaiting_frame: Cell<bool>,
}

impl PdfSession {
    // Use the same Tinymist preview as Live. A direct Edit PDF launch may
    // have reached us before Live started, so initialize lazily in that case.
    async fn point(
        &self,
        page: u32,
        (x, y): (f32, f32),
        cx: &mut gpui::AsyncWindowContext,
    ) -> Result<Option<pdf_source::SourcePoint>> {
        use async_tungstenite::tungstenite::Message;
        use futures::FutureExt as _;
        let (server, port) = self.owner.update(cx, |p, cx| {
            self.current(p, cx)?;
            ensure!(
                !p.root.read(cx).is_dirty(),
                message(
                    "Save the manuscript before editing its PDF.",
                    "PDFを編集する前に原稿を保存してください。"
                )
            );
            Ok::<_, anyhow::Error>((
                p.lookup(cx).map(|(s, _)| s),
                p.session.as_ref().map(|_| p.mapping_port),
            ))
        })??;
        let Some(server) = server else {
            return Ok(None);
        };
        let port = if let Some(port) = port {
            port
        } else {
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let session = Session {
                server,
                id: format!(
                    "zed-edit-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ),
            };
            let port = session.start(self.path.clone(), false, true, false).await?;
            let installed = self
                .owner
                .update(cx, |p, cx| {
                    if self.current(p, cx).is_err() || p.session.is_some() {
                        return false;
                    }
                    p.session = Some(session.clone());
                    p.mapping_port = port;
                    true
                })
                .unwrap_or(false);
            if !installed {
                let _ = command(
                    &session.server,
                    "tinymist.doKillPreview",
                    vec![json!(session.id)],
                )
                .await;
                anyhow::bail!(message(
                    "The preview changed. Select the text again.",
                    "プレビューが変わりました。本文を選び直してください。"
                ))
            }
            self.awaiting_frame.set(true);
            port
        };
        let mut socket = live_preview::connect(port).await?;
        // Keep waiting on retry if the previous socket timed out before its
        // first frame. Having a port alone doesn't imply compiled content.
        if self.awaiting_frame.get() {
            // A new data-plane socket can accept src-point before the
            // compiler has a document. Tinymist drops that request silently.
            // Only a cold Edit PDF launch needs this initial frame.
            let ready = async {
                socket.send(Message::Text("current".into())).await?;
                while let Some(packet) = futures::StreamExt::next(&mut socket).await {
                    let packet = packet?;
                    ensure!(
                        !packet.is_close(),
                        message("Preview closed", "プレビューが閉じられました。")
                    );
                    let raw = packet.into_data();
                    if raw.starts_with(b"diff-v1,") || raw.starts_with(b"new,") {
                        return anyhow::Ok(());
                    }
                }
                anyhow::bail!(message(
                    "Preview disconnected",
                    "プレビューとの接続が切れました。"
                ))
            };
            futures::select_biased! {
                result = ready.fuse() => result?,
                _ = smol::Timer::after(Duration::from_secs(5)).fuse() =>
                    anyhow::bail!(message("Tinymist is still preparing the document. Select the text again.", "Tinymistが原稿を読み込んでいます。少し待ってから本文を選び直してください。"))
            }
            self.awaiting_frame.set(false);
        }
        let (tx, rx) = smol::channel::bounded(1);
        // Zed handles window/showDocument in the active pane. Activate the
        // source pane before sending the point, not the PDF tab.
        let (workspace, editor) = self.owner.update(cx, |p, cx| {
            self.current(p, cx)?;
            let ws = p.workspace.upgrade().context(message(
                "Workspace closed",
                "ワークスペースが閉じられました。",
            ))?;
            let ed = p
                .root_editor(cx)
                .or_else(|| p.editor.upgrade())
                .context(message(
                    "Open the source first.",
                    "先に原稿を開いてください。",
                ))?;
            p.mapping_reply = Some(tx);
            anyhow::Ok((ws, ed))
        })??;
        workspace.update_in(cx, |ws, win, cx| {
            if ws
                .active_item(cx)
                .is_none_or(|item| item.item_id() != editor.entity_id())
            {
                ws.activate_item(&editor, true, false, win, cx);
            }
        })?;
        let position = json!({"page_no":page,"x":x,"y":y});
        let response = async {
            socket
                .send(Message::Text(format!("src-point {position}").into()))
                .await?;
            let result = futures::select_biased! {
                v=rx.recv().fuse()=>v.ok(),
                _=smol::Timer::after(Duration::from_millis(800)).fuse()=>None
            };
            anyhow::Ok(result)
        }
        .await;
        self.owner.update(cx, |p, _| {
            if p.live
                .as_ref()
                .is_some_and(|l| l.entity_id() == self.surface.entity_id())
            {
                p.mapping_reply = None;
            }
        })?;
        let point = response?.context(message(
            "Tinymist could not identify this text. Select a shorter phrase or edit the source.",
            "原稿での位置を特定できません。短い範囲を選ぶか、原稿で編集してください。",
        ))?;
        log::debug!("PDF source mapping page={page} resolved=true");
        Ok(Some(point))
    }

    fn current(&self, p: &Preview, cx: &mut App) -> Result<()> {
        ensure!(
            p.mode == Mode::Edit
                && cx.global::<Features>().edit_pdf
                && !p.failed
                && p.pdf_job.is_none()
                && path_of(&p.root, cx).as_ref() == Some(&self.path)
                && p.live
                    .as_ref()
                    .is_some_and(|s| self.surface.entity_id() == s.entity_id())
                && workspace_root(&p.project, &self.path, cx)? == self.root,
            message(
                "The PDF has changed. Reload it to continue.",
                "PDF が変わりました。再読み込みしてください。"
            )
        );
        Ok(())
    }

    async fn change(
        &self,
        page: u32,
        old: String,
        new: Option<String>,
        line_hint: Option<String>,
        equation: Option<u32>,
        anchor: Option<pdf_source::SourcePoint>,
        navigate: &mut Option<(PathBuf, u32)>,
        cx: &mut gpui::AsyncWindowContext,
    ) -> Result<(String, String)> {
        let ws = self.owner.update(cx, |p, cx| {
            self.current(p, cx)?;
            p.workspace.upgrade().context(message(
                "Workspace closed",
                "ワークスペースが閉じられました。",
            ))
        })??;
        let root = self.root.clone();
        let path = self.path.clone();
        let stamp = self.stamp.clone();
        // Verify and map the very same bytes, even if another application is saving.
        let sources = cx
            .background_spawn(async move { document_files::verified(&root, &path, &stamp) })
            .await?;
        // Tinymist sees unsaved chapters. Their layout can move the point
        // onto a different copy of the same text in the saved PDF.
        let dirty = ws.update(cx, |ws, cx| {
            ws.project()
                .read(cx)
                .opened_buffers(cx)
                .into_iter()
                .any(|buffer| {
                    buffer.read(cx).is_dirty()
                        && path_of(&buffer, cx)
                            .is_some_and(|p| sources.iter().any(|(file, _)| *file == p))
                })
        });
        ensure!(
            !dirty,
            message(
                "Save all chapters and refresh the PDF before editing.",
                "すべての章を保存し、PDFを更新してから編集してください。"
            )
        );
        let replacement = new.clone();
        let (result, location) = cx
            .background_spawn(async move {
                let location = anchor.as_ref().and_then(|a| {
                    let (_, raw) = sources.iter().find(|(file, _)| file == &a.file)?;
                    Some((a.file.clone(), pdf_source::call_row(raw, a.row, &old)?))
                });
                let result = (|| {
                    if let Some(number) = equation {
                        return pdf_source::locate_equation(
                            sources,
                            number,
                            replacement.as_deref(),
                        );
                    }
                    if let Some(anchor) = anchor {
                        return pdf_source::locate_mapped(
                            sources,
                            &old,
                            &anchor,
                            replacement.as_deref(),
                        );
                    }
                    pdf_source::locate_with_line(
                        sources,
                        &old,
                        line_hint.as_deref(),
                        replacement.as_deref(),
                    )
                })();
                (result, location)
            })
            .await;
        *navigate = location;
        let target = result?;
        let file = target.file.clone();
        let literal = target.source[target.span.clone()].to_owned();
        // Clicking the preview makes its pane active. Opening a file in the
        // default pane would replace the preview before its input can focus.
        let (pane, path) = self.owner.update(cx, |p, cx| {
            self.current(p, cx)?;
            let editor = p
                .root_editor(cx)
                .or_else(|| p.editor.upgrade())
                .context(message(
                    "Open the source and try again.",
                    "原稿を開いてからもう一度お試しください。",
                ))?;
            let pane = ws
                .read(cx)
                .pane_for_item_id(editor.entity_id())
                .context(message(
                    "The source pane is no longer open.",
                    "原稿のペインが見つかりません。",
                ))?;
            ensure!(
                ws.read(cx)
                    .pane_for_item_id(self.owner.entity_id())
                    .is_none_or(|v| v != pane),
                message(
                    "Open the source and preview in separate panes.",
                    "原稿とプレビューを別のペインに開いてください。"
                )
            );
            let path = p
                .project
                .read(cx)
                .project_path_for_absolute_path(&file, cx)
                .context(message(
                    "Could not open the source file.",
                    "原稿を開けません。",
                ))?;
            anyhow::Ok((pane, path))
        })??;
        let item = ws
            .update_in(cx, |ws, win, cx| {
                ws.open_path(path, Some(pane.downgrade()), false, win, cx)
            })?
            .await?;
        let ed = item.downcast::<Editor>().context(message(
            "Could not open the source file.",
            "原稿を開けません。",
        ))?;
        let line = target.source[..target.span.start].matches('\n').count() + 1;
        let mut label = format!(
            "{}  L{line}",
            target
                .file
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
        );
        if let Some(number) = equation {
            label = if ui::vez_i18n::enabled() {
                format!("式（{number}） · {label}")
            } else {
                format!("Equation ({number}) · {label}")
            };
        }
        let save = self.owner.update_in(cx, |p, win, cx| {
            self.current(p, cx)?;
            let buffer = source(&ed, cx).context(message(
                "Could not find a Typst source file.",
                "Typst 原稿を確認できません。",
            ))?;
            let b = buffer.read(cx);
            ensure!(
                path_of(&buffer, cx).as_ref() == Some(&target.file)
                    && !b.is_dirty()
                    && !b.has_conflict()
                    && !b.read_only()
                    && !ed.read(cx).read_only(cx)
                    && b.text() == target.source,
                message(
                    "The source has unsaved changes or is read-only.",
                    "原稿に未保存の変更があるか、読み取り専用です。原稿を確認してください。"
                )
            );
            p.page = page.clamp(1, 100000);
            p.watch(&ed, win, cx);
            ed.update(cx, |ed, cx| {
                ed.change_selections(
                    SelectionEffects::scroll(Autoscroll::center()),
                    win,
                    cx,
                    |s| {
                        s.select_ranges(vec![
                            editor::MultiBufferOffset(target.span.start)
                                ..editor::MultiBufferOffset(target.span.end),
                        ])
                    },
                );
            });
            let Some(new) = new else {
                return anyhow::Ok(None);
            };
            buffer.update(cx, |b, cx| b.edit([(target.span, new)], None, cx));
            let task = ed.update(cx, |ed, cx| {
                ed.save(
                    workspace::item::SaveOptions {
                        format: false,
                        ..Default::default()
                    },
                    p.project.clone(),
                    win,
                    cx,
                )
            });
            Ok(Some(task))
        })??;
        if let Some(task) = save {
            task.await?;
            // A watched buffer normally emits Saved. Also cover chapters for
            // which the editor's subscription changed while saving.
            self.owner.update_in(cx, |p, win, cx| {
                if p.mode == Mode::Edit
                    && !p.failed
                    && p.pdf_job.is_none()
                    && p.live
                        .as_ref()
                        .is_some_and(|l| l.entity_id() == self.surface.entity_id())
                {
                    p.compile_pdf(win, true, cx);
                }
            })?;
        }
        Ok((label, literal))
    }
}

impl Preview {
    pub(super) fn listen_pdf(
        &self,
        rx: smol::channel::Receiver<pdf_source::EditRequest>,
        path: PathBuf,
        root: PathBuf,
        stamp: String,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(surface) = self.live.as_ref().map(|v| v.downgrade()) else {
            return;
        };
        cx.spawn_in(win, async move |owner, cx| {
            let session = PdfSession {
                owner,
                surface,
                path,
                root,
                stamp,
                awaiting_frame: Cell::new(false),
            };
            let mut checked = None;
            let mut anchor = None;
            while let Ok(request) = rx.recv().await {
                let applying = request.replacement.is_some();
                let verified = request.can_apply(checked.as_ref());
                let pdf_source::EditRequest {
                    id,
                    selection,
                    replacement: new,
                } = request;
                let pdf_source::Selection {
                    page,
                    old,
                    line,
                    equation,
                    position,
                } = selection;
                let mut navigate = None;
                let result = async {
                    if applying && !verified {
                        anyhow::bail!(message(
                            "Select the text again.",
                            "本文をもう一度選択してください。"
                        ));
                    }
                    if !applying {
                        anchor = None;
                        anchor = if equation.is_none() {
                            session.point(page, position, cx).await?
                        } else {
                            None
                        };
                    }
                    session
                        .change(
                            page,
                            old,
                            new,
                            line.clone(),
                            equation,
                            anchor.clone(),
                            &mut navigate,
                            cx,
                        )
                        .await
                }
                .await;
                let Ok(Some(view)) = session.owner.update(cx, |p, _| {
                    p.live
                        .as_ref()
                        .filter(|s| session.surface.entity_id() == s.entity_id())
                        .cloned()
                }) else {
                    break;
                };
                let mut retry = false;
                let (ok, mut note, literal) = match result {
                    Ok((label, literal)) => {
                        if !applying {
                            checked = Some(pdf_source::Selection {
                                page,
                                old: literal.clone(),
                                line,
                                equation,
                                position,
                            });
                        }
                        (true, label, Some(literal))
                    }
                    Err(e) => {
                        if !applying {
                            checked = None;
                        }
                        let text = if let Some(issue) = e.downcast_ref::<pdf_source::EditIssue>() {
                            retry = issue.try_shorter_selection();
                            issue.explain(ui::vez_i18n::enabled())
                        } else {
                            e.to_string()
                        };
                        (false, text, None)
                    }
                };
                if !ok && !applying && equation.is_some() && anchor.is_none() {
                    match session.point(page, position, cx).await {
                        Ok(result) => anchor = result,
                        Err(error) => {
                            note.push_str(message(
                                " Could not locate the equation in the source. ",
                                " 数式の参照先を確認できませんでした。",
                            ));
                            note.push_str(&error.to_string());
                        }
                    }
                }
                let fallback = navigate
                    .or_else(|| anchor.as_ref().map(|a| (a.file.clone(), a.row)))
                    .unwrap_or_else(|| (session.path.clone(), u32::MAX));
                view.update(cx, |v, cx| {
                    v.reply(id, ok, retry, note, literal, Some(fallback), cx)
                });
                // A successful save invalidates this PDF's source offsets.
                // The refreshed PDF installs a new listener with a new stamp.
                if applying && ok {
                    break;
                }
            }
        })
        .detach();
    }
}
