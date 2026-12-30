// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
struct CompileStatus;
impl lsp::notification::Notification for CompileStatus {
    type Params = Value;
    const METHOD: &'static str = "tinymist/compileStatus";
}
type StatusTargets = Arc<std::sync::Mutex<Vec<(WeakEntity<Preview>, PathBuf)>>>;
#[derive(Default)]
pub(super) struct CompileObservers(Vec<(std::sync::Weak<LanguageServer>, StatusTargets)>);
impl gpui::Global for CompileObservers {}

// LSP allows a single handler per method and server. Several workspaces
// can share one Tinymist. Keep weak targets, and never route by name alone.
pub(super) fn watch_compiler(
    server: &Arc<LanguageServer>,
    path: &std::path::Path,
    cx: &mut Context<Preview>,
) {
    let owner = cx.weak_entity();
    let target = path.to_owned();
    let observers = &mut cx.global_mut::<CompileObservers>().0;
    observers.retain(|(s, _)| s.strong_count() > 0);
    let weak = Arc::downgrade(server);
    let targets = if let Some((_, targets)) = observers.iter().find(|(s, _)| s.ptr_eq(&weak)) {
        targets.clone()
    } else {
        let targets = StatusTargets::default();
        observers.push((weak.clone(), targets.clone()));
        let listeners = targets.clone();
        let server_id = server.server_id();
        server
            .on_notification::<CompileStatus, _>(move |msg: Value, cx| {
                let Some(name) = msg["path"].as_str() else {
                    return;
                };
                let name = name.trim_start_matches('/');
                let Some(state) = msg["status"].as_str() else {
                    return;
                };
                if name.is_empty() {
                    return;
                }
                let Ok(list) = listeners.lock().map(|mut v| {
                    v.retain(|(t, _)| t.upgrade().is_some());
                    v.iter()
                        .filter(|(_, file)| file.ends_with(name))
                        .cloned()
                        .collect::<Vec<_>>()
                }) else {
                    return;
                };
                for (target, file) in list {
                    target
                        .update(cx, |preview, cx| {
                            if preview.mode != Mode::Live
                                || path_of(&preview.root, cx).as_ref() != Some(&file)
                                || preview
                                    .session
                                    .as_ref()
                                    .is_some_and(|s| s.server.server_id() != server_id)
                            {
                                return;
                            }
                            if preview.compilation.record(state, &msg, Instant::now()) {
                                preview.notify_status(cx);
                            }
                        })
                        .ok();
                }
            })
            .detach();
        targets
    };
    if let Ok(mut list) = targets.lock() {
        list.retain(|(t, _)| t.entity_id() != owner.entity_id() && t.upgrade().is_some());
        list.push((owner, target));
    }
}

impl Preview {
    // The preview toolbar does not display compiler metrics. Notify just
    // the owning status item after any active workspace borrow has ended.
    pub(super) fn notify_status(&self, cx: &mut App) {
        if !ui::vez_i18n::option("status") {
            return;
        }
        let owner = self.workspace.clone();
        cx.defer(move |cx| {
            if let Some(ws) = owner.upgrade()
                && let Some(item) = ws
                    .read(cx)
                    .status_bar()
                    .read(cx)
                    .item_of_type::<DocumentStatus>()
            {
                cx.notify(item.entity_id());
            }
        });
    }
}

pub(super) struct DocumentStatus(pub(super) WeakEntity<Workspace>);
impl workspace::StatusItemView for DocumentStatus {
    fn set_active_pane_item(
        &mut self,
        _: Option<&dyn workspace::ItemHandle>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
    }
    fn hide_setting(&self, _: &App) -> Option<workspace::HideStatusItem> {
        None
    }
}

impl Render for DocumentStatus {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use ui::vez_i18n::{label as tr, option};
        let empty = || div().into_any_element();
        if !option("status") {
            return empty();
        }
        let Some(ws) = self.0.upgrade() else {
            return empty();
        };
        let Some(view) = ws.read(cx).items_of_type::<Preview>(cx).next() else {
            return empty();
        };
        let p = view.read(cx);
        if p.mode != Mode::Live {
            return empty();
        }
        let info = &p.compilation;
        let ja = ui::vez_i18n::enabled();
        let pending = p.preferences.save_only
            && (p.root.read(cx).is_dirty()
                || p.editor
                    .upgrade()
                    .and_then(|ed| source(&ed, cx))
                    .is_some_and(|b| b.read(cx).is_dirty()));
        let mut fields = Vec::new();
        if option("source-name")
            && let Some(path) = path_of(&p.root, cx)
        {
            fields.push(
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            );
        }
        if option("compile-state") {
            let state = match info.state.as_str() {
                _ if pending => {
                    if ja {
                        "保存待ち"
                    } else {
                        "Waiting for save"
                    }
                }
                "compileError" => tr("Compile error"),
                "compiling" => tr("Compiling…"),
                "compileSuccess" => tr("Compiled"),
                _ if p.failed => tr("Compile error"),
                _ => "",
            };
            if !state.is_empty() {
                fields.push(state.to_owned());
            }
        }
        if let Some((w, c, n)) = info.counts {
            let mut counts = Vec::new();
            for (id, num, en, jp) in [
                ("characters", c, " characters", "字"),
                ("words", w, " words", "語"),
                ("pages", n, " pages", "ページ"),
            ] {
                if option(id) {
                    counts.push(format!("{num}{}", if ja { jp } else { en }));
                }
            }
            if !counts.is_empty() && (pending || p.failed || info.state != "compileSuccess") {
                fields.push(
                    if ja {
                        "前回成功時"
                    } else {
                        "Last successful build"
                    }
                    .to_string(),
                );
            }
            fields.extend(counts);
        }
        if fields.is_empty() {
            return empty();
        }
        Button::new("vez-document-status", fields.join(" · "))
            .on_click(|_, win, cx| win.dispatch_action(Box::new(DocumentSummary), cx))
            .into_any_element()
    }
}

// Each report is a separate read-only GPUI editor, with the user's normal
// selection and copy bindings. It is not a project tab or a dirty buffer.
struct ToolReport {
    editor: Entity<Editor>,
    hint: &'static str,
    restore: Option<smol::channel::Sender<()>>,
}

impl Render for ToolReport {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .bg(cx.theme().colors().editor_background)
            .child(div().flex_1().min_h_0().w_full().child(self.editor.clone()))
            .when_some(self.restore.clone(), |view, send| {
                let label = if ui::vez_i18n::enabled() {
                    "エディタに復元"
                } else {
                    "Restore to editor"
                };
                view.child(
                    Button::new("restore-draft", label).on_click(move |_, win, _| {
                        let _ = send.try_send(());
                        win.remove_window();
                    }),
                )
            })
            .child(
                div().px_3().py_2().child(
                    Label::new(self.hint)
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                ),
            )
    }
}

async fn show_report(mode: &str, text: String, cx: &mut gpui::AsyncWindowContext) -> Result<()> {
    report_window(mode, text, None, cx).await
}

pub(super) async fn report_window(
    mode: &str,
    text: String,
    restore: Option<smol::channel::Sender<()>>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let ja = ui::vez_i18n::enabled();
    let (en, jp) = match mode {
        "draft" => ("Review draft", "下書きの変更を確認"),
        "tm-summary" => ("Document summary", "原稿の統計"),
        "tm-ast" => ("Typst syntax tree", "Typst の構文木"),
        "tm-server" => ("Tinymist server statistics", "Tinymist サーバーの統計"),
        "tm-activity" => ("Tinymist requests", "Tinymist の通信記録"),
        "tm-record" => ("Recording Tinymist requests", "Tinymist の通信を記録中"),
        "tm-profile" => ("Compilation time", "組版時間"),
        "tm-test" => ("Test results", "テスト結果"),
        _ => ("Coverage", "カバレッジ"),
    };
    let title = if ja { jp } else { en };
    let recording = mode == "tm-record";
    let (done, closed) = smol::channel::bounded(1);
    cx.open_window(gpui::WindowOptions::default(), move |win, cx| {
        win.set_window_title(title);
        if recording {
            win.on_window_should_close(cx, move |_, _| {
                let _ = done.try_send(());
                true
            });
        }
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
        win.focus(&editor.focus_handle(cx), cx);
        let hint = match (ja, recording, cfg!(target_os = "macos")) {
            (true, true, _) => "このウィンドウを閉じると記録を終了します。",
            (false, true, _) => "Close this window to stop recording.",
            (true, _, true) => "⌘A で全文を選択し、⌘C でコピーできます。",
            (false, _, true) => "Press ⌘A to select the entire report, then ⌘C to copy it.",
            (true, _, _) => "Ctrl+A で全文を選択し、Ctrl+C でコピーできます。",
            (false, _, _) => "Press Ctrl+A to select the entire report, then Ctrl+C to copy it.",
        };
        let hint = if restore.is_none() {
            hint
        } else if ja {
            "保存するまでディスク上の原稿は変わりません。"
        } else {
            "Your file won’t change until you save it."
        };
        cx.new(|_| ToolReport {
            editor,
            hint,
            restore,
        })
    })
    .await?;
    if recording {
        closed.recv().await.ok();
    }
    Ok(())
}

pub(super) async fn tinymist_tool(
    mode: &'static str,
    mut data: Value,
    server: Option<Arc<LanguageServer>>,
    workspace: &WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<Value> {
    if matches!(mode, "tm-profile" | "tm-cov" | "tm-test") {
        let report =
            cx.background_executor()
                .spawn(async move {
                    compile_report::run(&preview_platform::tinymist()?, mode, &data).await
                })
                .await?;
        show_report(mode, report, cx).await?;
        return Ok(Value::Null);
    }
    let server =
        server.context("Tinymist is not running. Check the Typst extension and project trust.")?;
    let file = data["file"].clone();
    let doc = if data["main"].is_string() {
        data["main"].clone()
    } else {
        file.clone()
    };
    macro_rules! run {
        ($name:expr $(,$arg:expr)*) => {
            command(&server,$name,vec![$($arg),*]).await?.unwrap_or(Value::Null)
        }
    }
    match mode {
        "tm-activity" => {
            let profile = Arc::new(std::sync::Mutex::new(
                server_activity::ServerActivity::default(),
            ));
            let observer = profile.clone();
            let guard = server.on_io(move |kind, message| {
                if matches!(kind, lsp::IoKind::StdErr) {
                    return;
                }
                if let Ok(mut stats) = observer.lock() {
                    stats.observe(matches!(kind, lsp::IoKind::StdIn), message, Instant::now());
                }
            });
            let instructions = if ui::vez_i18n::enabled() {
                "原稿に戻り、調べたい操作を行ってください。記録を終えると、通信の回数や応答時間が表示されます。"
            } else {
                "Return to the document and try the actions you want to measure. Stop recording to see request counts and response times."
            };
            show_report("tm-record", instructions.to_owned(), cx).await?;
            drop(guard);
            data["report"] = json!(
                profile
                    .lock()
                    .map_err(|_| anyhow::anyhow!("Could not read profile"))?
                    .summary(ui::vez_i18n::enabled())
            );
        }
        "tm-pin" | "tm-unpin" => {
            run!(
                "tinymist.pinMain",
                if mode == "tm-pin" { file } else { Value::Null }
            );
            return Ok(Value::Null);
        }
        "tm-clear" => {
            run!("tinymist.doClearCache");
            return Ok(Value::Null);
        }
        "tm-ansi" => {
            return Ok(
                json!({"clipboard":run!("tinymist.exportAnsiHighlight",file,data["range"].take())}),
            );
        }
        "tm-ast" => data["report"] = run!("tinymist.exportAst", file, data["range"].take()),
        "tm-server" => data["report"] = run!("tinymist.getServerInfo"),
        "tm-label" => data["rows"] = run!("tinymist.getWorkspaceLabels"),
        "tm-font" | "tm-summary" => {
            if mode == "tm-font" || data["checkFonts"] == true {
                let mut fonts = run!("tinymist.getResources", json!("/fonts"));
                data["families"] = fonts
                    .get_mut("families")
                    .map(Value::take)
                    .unwrap_or_default();
            }
            let mut metrics = run!("tinymist.getDocumentMetrics", doc.clone());
            data["used"] = metrics
                .get_mut("fontInfo")
                .map(Value::take)
                .unwrap_or_default();
            if mode == "tm-summary" {
                let mut export = run!(
                    "tinymist.exportText",
                    doc,
                    json!({}),
                    json!({"write":false})
                );
                data["encoded"] = export.get_mut("data").map(Value::take).unwrap_or_default();
            }
        }
        "tm-symbol" => {
            let mut symbols = run!("tinymist.getResources", json!("/symbols"));
            if let Some(list) = symbols["symbols"].as_array_mut() {
                for symbol in list {
                    if let Some(obj) = symbol.as_object_mut() {
                        obj.remove("glyph");
                    }
                }
            }
            data["rows"] = symbols["symbols"].take();
        }
        "tm-export" | "tm-show" => {
            let (command_name, opts) = if mode == "tm-show" {
                ("tinymist.exportPdf", json!({}))
            } else {
                use writing_picker::Input;
                let formats = [
                    ("PDF", "tinymist.exportPdf"),
                    ("PNG", "tinymist.exportPng"),
                    ("SVG", "tinymist.exportSvg"),
                    ("Text", "tinymist.exportText"),
                    ("HTML", "tinymist.exportHtml"),
                    ("Markdown", "tinymist.exportMarkdown"),
                    ("LaTeX", "tinymist.exportTeX"),
                    ("Query", "tinymist.exportQuery"),
                ];
                let title = if ui::vez_i18n::enabled() {
                    "書き出す形式を選択"
                } else {
                    "Choose an export format"
                };
                let labels = formats.iter().map(|(name, _)| name.to_string()).collect();
                let choice = workspace.update_in(cx, |ws, win, cx| {
                    writing_picker::pick(ws, win, cx, title, labels)
                })?;
                let Ok(Some(index)) = choice.recv().await else {
                    return Ok(Value::Null);
                };
                let (name, command) = formats[index];
                let options = match name {
                    "PNG" => {
                        let Some(value) = Input::Resolution.ask("144".into(), cx).await? else {
                            return Ok(Value::Null);
                        };
                        json!({"ppi":value.parse::<u32>()?})
                    }
                    "Query" => {
                        let Some(value) = Input::Selector
                            .ask("heading".into(), cx)
                            .await?
                            .filter(|s| !s.is_empty())
                        else {
                            return Ok(Value::Null);
                        };
                        json!({"selector":value,"format":"json","pretty":true})
                    }
                    _ => json!({}),
                };
                (command, options)
            };
            let mut result = run!(command_name, doc, opts, json!({"write":false}));
            // A server can return the old output path alongside fresh in-memory bytes.
            // Only the bytes represent this request, including dirty chapters.
            if mode == "tm-show" {
                let Value::String(encoded) = result["data"].take() else {
                    anyhow::bail!("No compiled PDF")
                };
                let pdf = cx
                    .background_spawn(
                        async move { writing_files::snapshot(&writing_data()?, &encoded) },
                    )
                    .await?;
                return Ok(json!({"pdf":pdf}));
            }
            data["output"] = json!(command_name);
            data["rows"] = if result["items"].is_array() {
                result["items"].take()
            } else {
                Value::Array(vec![result])
            };
            #[cfg(unix)]
            return tinymist_portable::show(mode,data,workspace,cx).await;
            #[cfg(not(unix))]
            return writing_request("tm-export", data).await;
        }
        "tm-package" | "tm-create-package" => {
            let dirs = run!("tinymist.getResources", json!("/dir/package/local"));
            data["packageDir"] = dirs[0].clone();
        }
        "tm-gallery" | "tm-insert" => {
            #[cfg(unix)]
            let choice=tinymist_portable::gallery(workspace,cx).await?;
            #[cfg(not(unix))]
            let choice = writing_request(
                "tm-gallery",
                json!({"file":data["file"],"root":data["root"],"text":"","output":mode}),
            )
            .await?;
            if choice.is_null() {
                return Ok(Value::Null);
            }
            let dir = PathBuf::from(choice["directory"].as_str().context("No destination")?);
            ensure!(dir.is_absolute(), "Choose a local directory");
            let result = run!(
                "tinymist.doInitTemplate",
                choice["spec"].clone(),
                json!(dir)
            );
            let entry = std::path::Path::new(
                result["entryPath"]
                    .as_str()
                    .context("Missing template entry")?,
            );
            ensure!(
                entry
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_))),
                "Invalid template entry"
            );
            if mode == "tm-insert" {
                data["packageDir"] = json!(dir);
                data["output"] = json!(dir.join(entry));
                #[cfg(unix)]
                return tinymist_portable::show(mode,data,workspace,cx).await;
                #[cfg(not(unix))]
                return writing_request("tm-insert", data).await;
            }
            return Ok(json!({"open":dir.join(entry)}));
        }
        _ => anyhow::bail!("Unknown Tinymist action"),
    }
    if matches!(mode, "tm-summary" | "tm-server" | "tm-ast" | "tm-activity") {
        let summary = mode == "tm-summary";
        let stats = mode == "tm-server";
        let report = cx
            .background_executor()
            .spawn(async move {
                if summary {
                    document_report::summary(&data)
                } else if stats {
                    document_report::server(&data["report"], data["japanese"] == true)
                } else {
                    match data["report"].take() {
                        Value::String(s) => Ok(s),
                        other => Ok(serde_json::to_string_pretty(&other)?),
                    }
                }
            })
            .await?;
        show_report(mode, report, cx).await?;
        return Ok(Value::Null);
    }
    #[cfg(unix)]
    return tinymist_portable::show(mode,data,workspace,cx).await;
    #[cfg(not(unix))]
    writing_request(mode, data).await
}

pub(crate) fn typst_menu() -> gpui::MenuItem {
    use gpui::{Menu, MenuItem};
    use ui::vez_i18n::label as tr;
    let visible = |item: &MenuItem| match item {
        MenuItem::Action { name, .. } if &**name == tr("Insert template…") => {
            ui::vez_i18n::option("template")
        }
        MenuItem::Action { name, .. } if &**name == tr("Profile document") => {
            ui::vez_i18n::option("profile")
        }
        _ => true,
    };
    MenuItem::submenu(
        Menu::new("Typst").items(
            [
                MenuItem::action(tr("Open preview"), OpenPreviewToTheSide),
                MenuItem::action(tr("Show PDF"), ShowPdf),
                MenuItem::action(tr("Export with Tinymist…"), ExportWithTinymist),
                MenuItem::separator(),
                MenuItem::action(tr("Writing tools…"), WritingTools),
                MenuItem::action(tr("Document summary"), DocumentSummary),
                MenuItem::action(tr("Insert symbol…"), InsertSymbol),
                MenuItem::action(tr("Insert label reference…"), DocumentLabels),
                MenuItem::action(tr("Font browser…"), FontBrowser),
                MenuItem::action(tr("Add font folder…"), AddFontDirectory),
                MenuItem::action(tr("Template gallery…"), TemplateGallery),
                MenuItem::action(tr("Insert template…"), InsertTemplate),
                MenuItem::submenu(Menu::new(tr("Packages")).items([
                    MenuItem::action(tr("Create local package…"), NewLocalPackage),
                    MenuItem::action(tr("Open local package…"), OpenLocalPackage),
                ])),
                MenuItem::submenu(
                    Menu::new("Tinymist").items(
                        [
                            MenuItem::action(tr("Pin main file"), PinMain),
                            MenuItem::action(tr("Unpin main file"), UnpinMain),
                            MenuItem::separator(),
                            MenuItem::action(tr("View syntax tree"), ViewSyntaxTree),
                            MenuItem::action(tr("Copy ANSI highlight"), CopyAnsiHighlight),
                            MenuItem::action(tr("Debug Typst"), typst_dap::DebugTypst),
                            MenuItem::action(tr("Profile document"), ProfileDocument),
                            MenuItem::action(tr("File coverage"), FileCoverage),
                            MenuItem::action(tr("Test coverage"), TestCoverage),
                            MenuItem::action(tr("Profile language server"), ProfileServer),
                            MenuItem::action(tr("Server statistics"), ServerStatistics),
                            MenuItem::action(tr("Language server logs"), TinymistLog),
                            MenuItem::action(tr("Clear Tinymist cache"), ClearTinymistCache),
                            MenuItem::action(tr("Restart Tinymist"), RestartTinymist),
                        ]
                        .into_iter()
                        .filter(visible),
                    ),
                ),
            ]
            .into_iter()
            .filter(visible),
        ),
    )
}
