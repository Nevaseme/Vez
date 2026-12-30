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
                // Sample once, before routing. This measures the callbacks,
                // not the time spent inside the compiler.
                let received = Instant::now();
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
                            if preview.compilation.record(state, &msg, received) {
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
        report_ui::show(workspace, mode, report, None, cx)?;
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
            if !report_ui::recording(workspace, cx).await? {
                return Ok(Value::Null);
            }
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
                let title = ui::vez_i18n::Message::ExportFormat.text();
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
            return tinymist_portable::export(data, cx).await;
        }
        "tm-package" | "tm-create-package" => {
            let dirs = run!("tinymist.getResources", json!("/dir/package/local"));
            data["packageDir"] = dirs[0].clone();
        }
        "tm-gallery" | "tm-insert" => {
            let Some(target) =
                tinymist_portable::gallery(mode == "tm-insert", workspace, cx).await?
            else {
                return Ok(Value::Null);
            };
            let dir = &target.dir;
            let result = run!("tinymist.doInitTemplate", json!(target.spec), json!(dir));
            let entry = result["entryPath"]
                .as_str()
                .context("Missing template entry")?
                .to_owned();
            // Keep the temporary template alive until its entry has been read.
            let folder = dir.clone();
            let path = cx
                .background_spawn(async move { tinymist_data::entry_path(&folder, &entry) })
                .await?;
            if mode == "tm-insert" {
                return tinymist_portable::insert_template(target, path, data, workspace, cx).await;
            }
            return Ok(json!({"open":path}));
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
        report_ui::show(workspace, mode, report, None, cx)?;
        return Ok(Value::Null);
    }
    tinymist_portable::show(mode, data, workspace, cx).await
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
                MenuItem::action(tr("Research tools…"), ResearchTools),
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
