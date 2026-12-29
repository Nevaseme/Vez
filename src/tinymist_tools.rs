// SPDX-License-Identifier: GPL-3.0-or-later
#[derive(Default, Clone, PartialEq)]
struct CompileInfo {
    state: String,
    counts: Option<(u64, u64, u64)>,
}
struct CompileStatus;
impl lsp::notification::Notification for CompileStatus {
    type Params = Value;
    const METHOD: &'static str = "tinymist/compileStatus";
}
type StatusTargets = Arc<std::sync::Mutex<Vec<(WeakEntity<Preview>, PathBuf)>>>;
#[derive(Default)]
struct CompileObservers(Vec<(std::sync::Weak<LanguageServer>, StatusTargets)>);
impl gpui::Global for CompileObservers {}

// LSP allows a single handler per method and server. Several workspaces
// can share one Tinymist. Keep weak targets, and never route by name alone.
fn watch_compiler(server: &Arc<LanguageServer>, path: &std::path::Path, cx: &mut Context<Preview>) {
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
                    v.clone()
                }) else {
                    return;
                };
                for (target, file) in list {
                    if !file.ends_with(name) {
                        continue;
                    }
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
                            let status = &mut preview.compilation;
                            let old = status.clone();
                            status.state = state.into();
                            let count = &msg["wordsCount"];
                            if let (Some(w), Some(c), Some(p)) = (
                                count["words"].as_u64(),
                                count["chars"].as_u64(),
                                msg["pageCount"].as_u64(),
                            ) && p > 0
                            {
                                status.counts = Some((w, c, p));
                            }
                            if old != *status {
                                cx.notify();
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
    fn compile_caption(&self) -> String {
        use ui::vez_i18n::label as tr;
        let label = match self.compilation.state.as_str() {
            "compiling" => tr("Compiling…"),
            "compileError" => tr("Compile error"),
            "compileSuccess" if self.preferences.save_only => tr("Showing saved preview"),
            "compileSuccess" => tr("Compiled"),
            _ => "",
        };
        if self.preferences.statistics
            && let Some((w, c, p)) = self.compilation.counts
        {
            return if ui::vez_i18n::enabled() {
                format!("{label}  ·  {c}文字  {w}語  {p}ページ")
            } else {
                format!("{label}  ·  {w} words  {c} characters  {p} pages")
            };
        }
        label.to_owned()
    }
}

fn source_range(data: &Value) -> Value {
    let text = data["text"].as_str().unwrap_or_default();
    let point = |n: u64| {
        let mut line = 0usize;
        let mut col = 0usize;
        for c in text.encode_utf16().take(n as usize) {
            if c == 10 {
                line += 1;
                col = 0;
            } else {
                col += 1;
            }
        }
        json!({"line":line,"character":col})
    };
    let a = data["start"].as_u64().unwrap_or_default();
    let b = data["end"].as_u64().unwrap_or_default();
    let (a, b) = if a == b { (0, u64::MAX) } else { (a, b) };
    json!({"range":{"start":point(a),"end":point(b)}})
}

async fn tinymist_tool(
    mode: &str,
    mut data: Value,
    server: Option<Arc<LanguageServer>>,
) -> Result<Value> {
    if matches!(mode, "tm-profile" | "tm-cov" | "tm-test") {
        return writing_request(mode, data).await;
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
            let _ =
                writing_request("tm-record", json!({"japanese":ui::vez_i18n::enabled()})).await?;
            drop(guard);
            data["report"] = json!(
                profile
                    .lock()
                    .map_err(|_| anyhow::anyhow!("Could not read profile"))?
                    .summary()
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
                json!({"clipboard":run!("tinymist.exportAnsiHighlight",file,source_range(&data))}),
            );
        }
        "tm-ast" => data["report"] = run!("tinymist.exportAst", file, source_range(&data)),
        "tm-server" => data["report"] = run!("tinymist.getServerInfo"),
        "tm-label" => data["rows"] = run!("tinymist.getWorkspaceLabels"),
        "tm-font" | "tm-summary" => {
            let fonts = run!("tinymist.getResources", json!("/fonts"));
            data["families"] = fonts["families"].clone();
            data["used"] = run!("tinymist.getDocumentMetrics", doc.clone())["fontInfo"].clone();
            if mode == "tm-summary" {
                let export = run!(
                    "tinymist.exportText",
                    doc,
                    json!({}),
                    json!({"write":false})
                );
                data["encoded"] = export["data"].clone();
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
                let choice = writing_request("tm-format", json!({})).await?;
                let name = match choice["format"].as_str() {
                    None => return Ok(Value::Null),
                    Some("PDF") => "tinymist.exportPdf",
                    Some("SVG") => "tinymist.exportSvg",
                    Some("PNG") => "tinymist.exportPng",
                    Some("HTML") => "tinymist.exportHtml",
                    Some("Markdown") => "tinymist.exportMarkdown",
                    Some("LaTeX") => "tinymist.exportTeX",
                    Some("Text") => "tinymist.exportText",
                    Some("Bundle") => "tinymist.exportBundle",
                    Some("Query") => "tinymist.exportQuery",
                    _ => anyhow::bail!("Unsupported export format"),
                };
                (name, choice["options"].clone())
            };
            let mut result = run!(command_name, doc, opts, json!({"write":false}));
            if mode == "tm-show"
                && let Some(saved) = result["path"].as_str()
                && std::path::Path::new(saved).is_file()
            {
                return Ok(json!({"pdf":saved}));
            }
            data["output"] = json!(command_name);
            data["rows"] = if result["items"].is_array() {
                result["items"].take()
            } else {
                Value::Array(vec![result])
            };
            return writing_request("tm-export", data).await;
        }
        "tm-package" | "tm-create-package" => {
            let dirs = run!("tinymist.getResources", json!("/dir/package/local"));
            data["packageDir"] = dirs[0].clone();
        }
        "tm-gallery" => {
            let choice = writing_request("tm-gallery", data).await?;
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
            return Ok(json!({"open":dir.join(entry)}));
        }
        _ => anyhow::bail!("Unknown Tinymist action"),
    }
    writing_request(mode, data).await
}

pub(crate) fn typst_menu() -> gpui::MenuItem {
    use gpui::{Menu, MenuItem};
    use ui::vez_i18n::label as tr;
    MenuItem::submenu(Menu::new("Typst").items([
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
        MenuItem::submenu(Menu::new(tr("Packages")).items([
            MenuItem::action(tr("Create local package…"), NewLocalPackage),
            MenuItem::action(tr("Open local package…"), OpenLocalPackage),
        ])),
        MenuItem::submenu(Menu::new("Tinymist").items([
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
        ])),
    ]))
}
