// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use editor::{SelectionEffects, scroll::Autoscroll};
use project::trusted_worktrees::TrustedWorktrees;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Live,
    Pdf,
    Edit,
    Draft,
    Page,
}

pub(super) fn workspace_root(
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

pub(super) fn compiler_options(
    project: &Entity<Project>,
    file: &std::path::Path,
    cx: &App,
) -> Value {
    let Some((tree, relative)) = project.read(cx).find_worktree(file, cx) else {
        return Value::Null;
    };
    let at = settings::SettingsLocation {
        worktree_id: tree.read(cx).id(),
        path: relative.as_ref(),
    };
    let Some(options) = project::lsp_store::language_server_settings_for(
        at,
        &LanguageServerName::new_static("tinymist"),
        cx,
    )
    .and_then(|lsp| lsp.settings.as_ref()) else {
        return Value::Null;
    };
    json!({"fonts":options["fontPaths"],"system":options["systemFonts"],"inputs":options["inputs"]})
}

pub(super) fn has_unsaved_files(
    project: &Entity<Project>,
    root: &std::path::Path,
    except: Option<&Entity<Buffer>>,
    cx: &App,
) -> bool {
    project
        .read(cx)
        .opened_buffers(cx)
        .into_iter()
        .any(|buffer| {
            Some(&buffer) != except
                && buffer.read(cx).is_dirty()
                && path_of(&buffer, cx).is_some_and(|path| path.starts_with(root))
        })
}

fn writing_helper() -> Result<util::command::Command> {
    use util::command::Stdio;
    let exe = preview_platform::helper("TypstTools")?;
    ensure!(
        exe.is_file(),
        "Writing tools are unavailable in this installation."
    );
    let mut child = util::command::new_command(&exe);
    child
        .current_dir(exe.parent().context("Missing app directory")?)
        .kill_on_drop(true)
        .stdout(Stdio::piped());
    Ok(child)
}

pub(super) async fn insert_dialog(
    kind: &str,
    file: &std::path::Path,
    root: &std::path::Path,
) -> Result<String> {
    use util::command::Stdio;
    let mut child = writing_helper()?
        .arg(kind)
        .arg(file)
        .arg(root)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let out = child.stdout.take().context("Missing output pipe")?;
    let err = child.stderr.take().context("Missing error pipe")?;
    let (data, log) = smol::future::try_zip(
        compiler::read_limited(out, 64 << 20),
        compiler::read_limited(err, 8 << 20),
    )
    .await?;
    ensure!(
        child.status().await?.success(),
        "{}",
        String::from_utf8_lossy(&log).trim()
    );
    let mut text = String::from_utf8(data)?;
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    Ok(text)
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
    if kind == "table" {
        return run_writing(ws, Some(editor), "new-table", None, window, cx);
    }
    if kind == "export-pdf" {
        export_saved_pdf(path, ws, window, cx);
        return;
    }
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
        if kind == "outline" {
            let rows = cx
                .background_spawn(async move { document_files::headings(&root, &path) })
                .await;
            let rows = match rows {
                Ok(rows) => rows,
                Err(e) => {
                    ws.update(cx, |ws, cx| ws.show_error(e, cx))?;
                    return Ok(());
                }
            };
            let labels = rows
                .iter()
                .map(|(title, file, line)| {
                    format!(
                        "{}  ·  {}:{}",
                        title,
                        file.file_name().unwrap_or_default().to_string_lossy(),
                        line + 1
                    )
                })
                .collect();
            let title = if ui::vez_i18n::enabled() {
                "保存済みの原稿から見出しを検索"
            } else {
                "Find a heading in the saved document"
            };
            let pick = ws.update_in(cx, |ws, win, cx| {
                writing_picker::pick(ws, win, cx, title, labels)
            })?;
            let Ok(Some(index)) = pick.recv().await else {
                return Ok(());
            };
            let (_, name, line) = rows.into_iter().nth(index).context("Missing heading")?;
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
        #[cfg(unix)]
        let inserted = writing_portable::image(&path,&root,cx).await;
        #[cfg(not(unix))]
        let inserted = insert_dialog(kind, &path, &root).await;
        let text = match inserted {
            Ok(text) if text.is_empty() => return Ok(()),
            Ok(text) => text,
            Err(err) => {
                ws.update(cx, |ws, cx| ws.show_error(err, cx))?;
                return Ok(());
            }
        };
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

pub(super) fn update_edit_command(cx: &mut App) {
    use std::any::TypeId;
    let enabled = cx.global::<Features>().edit_pdf;
    let filter = command_palette_hooks::CommandPaletteFilter::global_mut(cx);
    for (action, show) in [
        (TypeId::of::<EditPdf>(), enabled),
        (
            TypeId::of::<InsertTemplate>(),
            ui::vez_i18n::option("template"),
        ),
        (TypeId::of::<ReferenceList>(), ui::vez_i18n::option("panel")),
        (
            TypeId::of::<ProfileDocument>(),
            ui::vez_i18n::option("profile"),
        ),
    ] {
        if show {
            filter.show_action_types(&[action]);
        } else {
            filter.hide_action_types(&[action]);
        }
    }
}

macro_rules! writing_actions {
    ($($name:ident => $mode:literal),+ $(,)?) => {
        actions!(vez, [TinymistLog, $($name),+]);

        pub(super) fn register_writing_actions(ws: &mut Workspace) {
            $(ws.register_action(|ws, _: &$name, win, cx| {
                let ed = ws.item_for_action(win, cx).and_then(|i| i.act_as::<Editor>(cx));
                writing_command(ws, ed, $mode, win, cx);
            });)+
            ws.register_action(|_, _: &TinymistLog, win, cx| {
                win.dispatch_action(Box::new(language_tools::lsp_log_view::OpenLanguageServerLogs), cx);
            });
        }
    };
}

writing_actions! {
    WritingTools => "writing",
    Chemistry => "chemistry",
    ResearchTools => "research",
    DocumentSummary => "tm-summary",
    FontBrowser => "tm-font",
    AddFontDirectory => "font-dir",
    InsertSymbol => "tm-symbol",
    ViewSyntaxTree => "tm-ast",
    CopyAnsiHighlight => "tm-ansi",
    DocumentLabels => "tm-label",
    PinMain => "tm-pin",
    UnpinMain => "tm-unpin",
    ClearTinymistCache => "tm-clear",
    RestartTinymist => "tm-restart",
    ProfileDocument => "tm-profile",
    ProfileServer => "tm-activity",
    ServerStatistics => "tm-server",
    FileCoverage => "tm-cov",
    TestCoverage => "tm-test",
    ExportWithTinymist => "tm-export",
    ShowPdf => "tm-show",
    TemplateGallery => "tm-gallery",
    InsertTemplate => "tm-insert",
    NewLocalPackage => "tm-create-package",
    OpenLocalPackage => "tm-package",
    Cite => "cite",
    OpenReferencePdf => "reference",
    OpenPdf => "reader",
    OpenPdfAlternate => "reader-alternate",
    NewDocument => "new",
    FixSelection => "fix",
    ConvertLatexMath => "math",
    EditTable => "grid",
    ArrangeFigures => "arrange",
    PasteFigure => "paste",
    Review => "review",
    SpellCheck => "spell",
    ExportDocument => "export",
    Present => "present",
    PreviewSavedDocument => "external",
    MarkdownNotes => "notes",
    LinksAndBacklinks => "links",
    Recovery => "recovery",
}

// Snapshot only on explicit requests. Helpers receive text through a pipe,
// never on the command line. Accept a single bounded edit against its version.
pub(super) async fn writing_request(mode: &str, payload: Value) -> Result<Value> {
    use smol::io::AsyncWriteExt;
    use util::command::Stdio;
    let [pdf, png, svg] = settings_ui::typst_features::export_actions();
    let mut child = writing_helper()?
        .env("VEZ_AFTER_PDF", pdf)
        .env("VEZ_AFTER_PNG", png)
        .env("VEZ_AFTER_SVG", svg)
        .arg("writing")
        .arg(mode)
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().context("Missing input pipe")?;
    // The helper may keep a dialog open. Release both the document and
    // the wire buffer before waiting for it, especially for large PDFs.
    {
        let encoded = serde_json::to_vec(&payload)?;
        drop(payload);
        input.write_all(&encoded).await?;
        // On Windows the async pipe buffers writes on a worker thread.
        // Drain it before closing stdin or the helper can see a truncated request.
        input.flush().await?;
    }
    drop(input);
    let out = child.stdout.take().context("Missing output pipe")?;
    let bytes = compiler::read_limited(out, (64 << 20) - 1).await?;
    ensure!(child.status().await?.success(), "Writing tool failed");
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    let reply: Value = serde_json::from_slice(&bytes)?;
    if let Some(msg) = reply["error"].as_str() {
        anyhow::bail!("{msg}")
    }
    Ok(reply)
}

pub(super) fn valid_edit_range(b: &Buffer, start: usize, end: usize) -> bool {
    start <= end
        && end <= b.len()
        && b.clip_offset(start, language::Bias::Left) == start
        && b.clip_offset(end, language::Bias::Left) == end
}

pub(super) fn init_chemistry(cx: &mut App) {
    let mut registered = None;
    let mut snippets = move |cx: &App| {
        let enabled = ui::vez_i18n::option("chemistry");
        if registered == Some(enabled) {
            return;
        }
        if let Some(registry) = snippet_provider::SnippetRegistry::try_global(cx) {
            let body = if enabled { chemistry::snippets() } else { "{}" };
            if registry
                .register_snippets(std::path::Path::new("vez/typst.json"), body)
                .log_err()
                .is_some()
            {
                registered = Some(enabled);
            }
        }
    };
    snippets(cx);
    cx.observe_global::<Features>(move |cx| snippets(cx))
        .detach();
    cx.observe_new(|ed: &mut Editor, _, cx| {
        if !ed.mode().is_full() {
            return;
        }
        cx.subscribe(&cx.entity(), |editor, _, event: &EditorEvent, cx| {
            if let EditorEvent::InputHandled { text, .. } = event
                && text.len() <= 4096
                && text.contains('(')
            {
                import_chemistry(editor, cx);
            }
        })
        .detach();
    })
    .detach();
}

fn import_chemistry(editor: &Editor, cx: &mut Context<Editor>) {
    if !ui::vez_i18n::option("chemistry") || editor.selections.count() != 1 || editor.read_only(cx)
    {
        return;
    }
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return;
    };
    let Some(path) = path_of(&buffer, cx) else {
        return;
    };
    let snap = editor.display_snapshot(cx);
    let end = editor
        .selections
        .newest::<editor::MultiBufferOffset>(&snap)
        .range()
        .end
        .0;
    let b = buffer.read(cx);
    if !valid_edit_range(b, end, end) || b.len() > 1024 * 1024 || b.has_conflict() || b.read_only()
    {
        return;
    }
    let start = b.clip_offset(end.saturating_sub(512), language::Bias::Left);
    let prefix = b.text_for_range(start..end).collect::<String>();
    let Some((at, name)) = chemistry::candidate(&prefix) else {
        return;
    };
    let Some(project) = editor.project() else {
        return;
    };
    if workspace_root(project, &path, cx).is_err() {
        return;
    }
    let source = buffer.read(cx).text();
    let Ok(header) = chemistry::import(&source, start + at, name, true) else {
        return;
    };
    if !header.is_empty() {
        buffer.update(cx, |b, cx| b.edit([(0..0, header)], None, cx));
    }
}

pub(super) fn sheet_paste(
    editor: &mut Editor,
    raw: &str,
    has_image: bool,
    cx: &mut Context<Editor>,
) -> Option<String> {
    if raw.is_empty()
        || raw.len() > 1024 * 1024
        || editor.selections.count() != 1
        || editor.read_only(cx)
    {
        return None;
    }
    let table = raw.contains(['\t', '\n', '\r']) && ui::vez_i18n::option("paste-tables");
    if !table && !has_image {
        return None;
    }
    let buffer = editor.buffer().read(cx).as_singleton()?;
    path_of(&buffer, cx)?;
    if buffer.read(cx).len() > 8 * 1024 * 1024 || !figures::from_sheet() {
        return None;
    }
    if !table {
        return has_image.then(|| raw.to_string());
    }
    let snap = editor.display_snapshot(cx);
    let range = editor
        .selections
        .newest::<editor::MultiBufferOffset>(&snap)
        .range();
    if !range.is_empty() || !figures::blank_markup(&buffer.read(cx).text(), range.start.0) {
        return Some(raw.to_string());
    }
    Some(figures::table(raw).unwrap_or_else(|| raw.to_string()))
}

pub(super) fn doi_paste(
    editor: &Editor,
    text: &str,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    if text.len() <= 512 && text.starts_with('#') && chemistry::candidate(text).is_some() {
        let weak = cx.weak_entity();
        window.defer(cx, move |_, cx| {
            if let Some(ed) = weak.upgrade() {
                ed.update(cx, |e, cx| import_chemistry(e, cx));
            }
        });
        return;
    }
    use settings::VezDoiPaste;
    let mode = match cx.global::<Features>().doi_paste {
        VezDoiPaste::Text => return,
        VezDoiPaste::Cite => "doi-cite",
        VezDoiPaste::References => "doi-only",
    };
    if !(9..=512).contains(&text.len()) || !text.is_ascii() || text.contains(['\r', '\n']) {
        return;
    }
    let lower = text.trim().to_ascii_lowercase();
    if ![
        "10.",
        "doi:",
        "https://doi.org/10.",
        "http://doi.org/10.",
        "https://dx.doi.org/10.",
        "http://dx.doi.org/10.",
    ]
    .iter()
    .any(|p| lower.starts_with(*p))
        || !lower.contains('/')
        || editor.selections.count() != 1
        || editor.read_only(cx)
    {
        return;
    }
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return;
    };
    if path_of(&buffer, cx).is_none() || buffer.read(cx).len() > 8 * 1024 * 1024 {
        return;
    }
    let Some(ws) = editor.workspace() else { return };
    let version = buffer.read(cx).version();
    let ed = cx.weak_entity();
    let pasted = text.to_string();
    window.defer(cx, move |win, cx| {
        let Some(ed) = ed.upgrade() else { return };
        if buffer.read(cx).version() == version || source(&ed, cx) != Some(buffer) {
            return;
        }
        ws.update(cx, |ws, cx| {
            run_writing(ws, Some(ed), mode, Some(&pasted), win, cx)
        });
    });
}

fn writing_command(
    ws: &mut Workspace,
    ed: Option<Entity<Editor>>,
    mode: &'static str,
    win: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if mode == "writing" {
        let ja = ui::vez_i18n::enabled();
        let typst = ed.as_ref().is_some_and(|ed| source(ed, cx).is_some());
        let (commands, labels) = writing_picker::tools(typst, ja);
        let title = if ja {
            "執筆ツール"
        } else {
            "Writing tools"
        };
        let pick = writing_picker::pick(ws, win, cx, title, labels);
        cx.spawn_in(win, async move |ws, cx| {
            if let Ok(Some(index)) = pick.recv().await
                && let Some(&mode) = commands.get(index)
            {
                ws.update_in(cx, |ws, win, cx| writing_command(ws, ed, mode, win, cx))
                    .ok();
            }
        })
        .detach();
        return;
    }
    if matches!(mode, "reader" | "reader-alternate" | "font-dir") {
        let font = mode == "font-dir";
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: !font,
            directories: font,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(win, async move |ws, cx| {
            let result: Result<()> = async {
                let Some(path) = prompt.await??.and_then(|list| list.into_iter().next()) else {
                    return Ok(());
                };
                ensure!(path.is_absolute(), "Choose a local file or folder.");
                if font {
                    let dir = path.to_str().context("Invalid font directory")?.to_owned();
                    ws.update(cx, |_, cx| {
                        settings_ui::typst_features::add_font_directory(dir, cx)
                    })?;
                } else {
                    ensure!(
                        path.extension()
                            .is_some_and(|s| s.eq_ignore_ascii_case("pdf")),
                        "Choose a PDF file."
                    );
                    ws.update_in(cx, |ws, win, cx| {
                        let separate = cx
                            .global::<Features>()
                            .pdf_in_window(mode == "reader-alternate");
                        ReadingTab::open(ws, path, separate, win, cx);
                    })?;
                }
                Ok(())
            }
            .await;
            if let Err(err) = result {
                ws.update(cx, |ws, cx| ws.show_error(err, cx)).ok();
            }
        })
        .detach();
        return;
    }
    if mode == "arrange" {
        let result = (|| -> Result<()> {
            let preview = ws
                .items_of_type::<Preview>(cx)
                .find(|p| {
                    let p = p.read(cx);
                    p.mode == Mode::Live
                        && p.live.as_ref().is_some_and(|v| v.read(cx).can_reveal())
                        && ed
                            .as_ref()
                            .is_none_or(|e| source(e, cx).as_ref() == Some(&p.root))
                })
                .context(if ui::vez_i18n::enabled() {
                    "親原稿の Live プレビューを開いてください。"
                } else {
                    "Open the main document in Live preview first."
                })?;
            let p = preview.read(cx);
            let live = p.live.clone().context("No preview")?;
            let buffer = p.root.clone();
            let editor = ed
                .or_else(|| p.root_editor(cx))
                .context("Open the main source tab first.")?;
            let file = path_of(&buffer, cx).context("Save the Typst file first.")?;
            ensure!(
                !p.preferences.save_only || !buffer.read(cx).is_dirty(),
                "Save the file to refresh the save-only preview first."
            );
            ensure!(
                !editor.read(cx).read_only(cx) && buffer.read(cx).len() <= 8 * 1024 * 1024,
                "Use an editable document up to 8 MiB."
            );
            let root = workspace_root(ws.project(), &file, cx)?;
            ensure!(
                !has_unsaved_files(ws.project(), &root, Some(&buffer), cx),
                "Save changes in other Typst files first."
            );
            let options =
                json!({"file":file,"root":root,"compiler":compiler_options(ws.project(),&file,cx)});
            let sel = editor.update(cx, |e, cx| {
                let snap = e.display_snapshot(cx);
                e.selections
                    .newest::<editor::MultiBufferOffset>(&snap)
                    .range()
            });
            live.update(cx, |v, cx| {
                v.arrange(
                    editor.downgrade(),
                    buffer,
                    options,
                    sel.start.0..sel.end.0,
                    cx,
                )
            });
            Ok(())
        })();
        if let Err(error) = result {
            ws.show_error(error, cx);
        }
        return;
    }
    #[cfg(unix)]
    if mode == "paste" {
        if let Some(ed) = ed
            && let Some(item) = cx.read_from_clipboard()
            && item.entries().iter().any(|e| matches!(e, gpui::ClipboardEntry::Image(_)))
        {
            ed.update(cx, |ed, cx| ed.paste_item(&item, win, cx));
        } else {
            ws.show_error(anyhow::anyhow!("{}", writing_ui::writing_label(
                "Copy an image first.", "先に画像をコピーしてください。"
            )), cx);
        }
        return;
    }
    run_writing(ws, ed, mode, None, win, cx);
}

fn run_writing(
    ws: &mut Workspace,
    ed: Option<Entity<Editor>>,
    mode: &'static str,
    pasted: Option<&str>,
    win: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if matches!(mode, "tm-insert" | "tm-profile" | "uncited")
        && !ui::vez_i18n::option(match mode {
            "tm-insert" => "template",
            "tm-profile" => "profile",
            _ => "uncited",
        })
    {
        return;
    }
    const RESEARCH: [&str; 6] = [
        "plots",
        "regression",
        "algebra",
        "diagrams",
        "crystals",
        "spectra",
    ];
    let mut discovery = None;
    let mut preferred = None;
    let detached = mode == "new";
    let mut payload = Value::Null;
    let mut guard = None;
    let mut language_server = None;
    if !detached {
        let Some(ed) = ed else {
            ws.show_error(anyhow::anyhow!("Open a document first."), cx);
            return;
        };
        let Some(buffer) = ed.read(cx).buffer().read(cx).as_singleton() else {
            return;
        };
        let b = buffer.read(cx);
        let Some(path) = b.file().and_then(|f| f.as_local()).map(|f| f.abs_path(cx)) else {
            ws.show_error(
                anyhow::anyhow!("Save the file before using writing tools."),
                cx,
            );
            return;
        };
        let root = match workspace_root(ws.project(), &path, cx) {
            Ok(v) => v,
            Err(e) => {
                ws.show_error(e, cx);
                return;
            }
        };
        let tinymist = mode.starts_with("tm-");
        if tinymist {
            if source(&ed, cx).is_none() {
                ws.show_error(anyhow::anyhow!("Open a Typst document first."), cx);
                return;
            }
            if mode == "tm-restart" {
                ws.project().update(cx, |project, cx| {
                    project.restart_language_servers_for_buffers(
                        vec![buffer],
                        Default::default(),
                        cx,
                    )
                });
                return;
            }
        }
        let version = buffer.read(cx).version();
        let dirty = buffer.read(cx).is_dirty();
        payload = json!({"file":path,"root":root,"dirty":dirty,"japanese":ui::vez_i18n::enabled()});
        if matches!(mode, "doi-cite" | "doi-only" | "cite" | "uncited") {
            payload["bibliographyStyle"] = json!(cx.global::<Features>().bibliography_style);
        }
        if mode == "research" {
            for key in RESEARCH {
                payload["research"][key] = json!(ui::vez_i18n::option(key));
            }
        }
        if matches!(mode, "chemistry" | "research") {
            payload["rdkit"] = json!(ui::vez_i18n::option("rdkit"));
            payload["chemistryFolder"] = json!(ui::vez_i18n::image_folder());
            payload["chemistryAtRoot"] = json!(ui::vez_i18n::option("paste-project"));
        }
        // Tinymist already has the live document. Only send source text to
        // helpers that inspect or edit it. AST and ANSI need positions only.
        let text = match mode {
            "tm-label" | "tm-symbol" | "tm-font" | "tm-summary" | "tm-insert" => true,
            "export" | "present" | "external" => false,
            _ => !tinymist,
        };
        if text || matches!(mode, "tm-ast" | "tm-ansi") {
            if (text && buffer.read(cx).len() > 8 * 1024 * 1024)
                || ed.read(cx).selections.count() != 1
            {
                ws.show_error(
                    anyhow::anyhow!("Use one selection in a file up to 8 MiB."),
                    cx,
                );
                return;
            }
            let range = ed.update(cx, |editor, cx| {
                let snap = editor.display_snapshot(cx);
                editor
                    .selections
                    .newest::<editor::MultiBufferOffset>(&snap)
                    .range()
            });
            let (start, end) = (range.start.0, range.end.0);
            let b = buffer.read(cx);
            if !valid_edit_range(b, start, end) {
                return;
            }
            if text {
                let contents = b.text();
                let start = if let Some(raw) = pasted {
                    let Some(from) = end.checked_sub(raw.len()) else {
                        return;
                    };
                    if start != end
                        || contents.get(from..end) != Some(raw)
                        || b.has_conflict()
                        || b.read_only()
                    {
                        return;
                    }
                    from
                } else {
                    start
                };
                // Only the Windows dialogs use UTF-16 offsets. Native reports
                // can slice the immutable UTF-8 source snapshot directly.
                if matches!(
                    mode,
                    "tm-summary"
                        | "new-table"
                        | "grid"
                        | "cite"
                        | "uncited"
                        | "reference"
                        | "doi-cite"
                        | "doi-only"
                ) || cfg!(unix) {
                    payload["start"] = json!(start);
                    payload["end"] = json!(end);
                } else {
                    payload["start"] = json!(b.offset_to_offset_utf16(start).0);
                    payload["end"] = json!(b.offset_to_offset_utf16(end).0);
                }
                payload["text"] = Value::String(contents);
            } else {
                let point = |offset| {
                    let p = b.offset_to_point_utf16(offset);
                    json!({"line":p.row, "character":p.column})
                };
                let (a, b) = if start == end {
                    (0, b.len())
                } else {
                    (start, end)
                };
                payload["range"] = json!({"range":{"start":point(a), "end":point(b)}});
            }
        }
        let pinned = pinned_document(cx)
            .and_then(|b| path_of(&b, cx))
            .filter(|p| p.starts_with(&root));
        let main = pinned.or_else(|| {
            ws.items_of_type::<Preview>(cx)
                .next()
                .and_then(|p| {
                    let p = p.read(cx);
                    if p.root == buffer || p.research.contains(&path) {
                        path_of(&p.root, cx)
                    } else {
                        None
                    }
                })
                .filter(|p| p.starts_with(&root))
        });
        payload["main"] = json!(main);
        if !tinymist || matches!(mode, "tm-profile" | "tm-test" | "tm-cov") {
            let dirty_files: Vec<_> = ws
                .project()
                .read(cx)
                .opened_buffers(cx)
                .into_iter()
                .filter_map(|v| {
                    v.read(cx)
                        .is_dirty()
                        .then(|| v.read(cx).file()?.as_local().map(|f| f.abs_path(cx)))
                        .flatten()
                })
                .filter(|p| p.starts_with(&root))
                .collect();
            payload["dirtyFiles"] = json!(dirty_files);
        }
        if matches!(mode, "export" | "present") {
            payload["compiler"] =
                compiler_options(ws.project(), main.as_deref().unwrap_or(&path), cx);
        }
        if tinymist {
            if mode == "tm-summary" {
                if let Some((elapsed, pages)) = ws.items_of_type::<Preview>(cx).find_map(|v| {
                    let p = v.read(cx);
                    let info = &p.compilation;
                    (path_of(&p.root, cx).as_ref() == Some(main.as_ref().unwrap_or(&path))
                        && info.state == "compileSuccess")
                        .then_some((info.elapsed, info.counts.map(|(_, _, pages)| pages)))
                }) {
                    payload["elapsed"] = json!(elapsed);
                    if let Some(pages) = pages {
                        payload["page"] = json!(pages);
                    }
                }
                payload["checkFonts"] = json!(ui::vez_i18n::option("missing-fonts"));
            }
            if main.is_none()
                && ui::vez_i18n::option("auto-root")
                && matches!(
                    mode,
                    "tm-show" | "tm-export" | "tm-summary" | "tm-font" | "tm-profile"
                )
                && ws
                    .project()
                    .read(cx)
                    .find_worktree(&path, cx)
                    .is_some_and(|(t, _)| !t.read(cx).is_single_file())
            {
                discovery = discover_documents(ws.project(), &root, &path, cx);
                if discovery.is_none() {
                    ws.show_error(
                        anyhow::anyhow!("Save the open chapters or select a main document first."),
                        cx,
                    );
                    return;
                }
                preferred = ws.database_id().and_then(|id| {
                    preview_db::PreviewDb::global(cx)
                        .preferred_document(id, path.clone())
                        .log_err()
                        .flatten()
                });
            }
            let project = ws.project().read(cx);
            language_server = project
                .language_server_id_for_name(
                    buffer.read(cx),
                    &LanguageServerName::new_static("tinymist"),
                    cx,
                )
                .and_then(|id| project.lsp_store().read(cx).language_server_for_id(id));
            if mode == "tm-summary"
                && let Some(server) = &language_server
            {
                let mut errors = 0usize;
                let mut warnings = 0usize;
                for item in buffer.read(cx).buffer_diagnostics(Some(server.server_id())) {
                    match item.diagnostic.severity {
                        lsp::DiagnosticSeverity::ERROR => errors += 1,
                        lsp::DiagnosticSeverity::WARNING => warnings += 1,
                        _ => {}
                    }
                }
                payload["diagnostics"] = json!([errors, warnings]);
            }
        }
        guard = Some((ed.downgrade(), buffer, version, path));
    }
    cx.spawn_in(win, async move |ws, cx| {
        if let Some(scan) = discovery {
            let candidates = scan.await;
            if let Some(chosen) =
                preferred.filter(|p| candidates.contains(p) || json!(p) == payload["file"])
            {
                payload["main"] = json!(chosen);
            } else if candidates.len() == 1 {
                payload["main"] = json!(candidates[0]);
            } else if candidates.len() > 1 {
                ws.update(cx, |ws, cx| {
                    ws.show_error(
                        anyhow::anyhow!("Choose a preview document before exporting this chapter."),
                        cx,
                    )
                })
                .ok();
                return;
            }
        }
        if mode == "tm-profile" {
            let target = payload["main"]
                .as_str()
                .or_else(|| payload["file"].as_str());
            let Some(file) = target else { return };
            let Ok(options) = ws.update(cx, |ws, cx| {
                compiler_options(ws.project(), std::path::Path::new(file), cx)
            }) else {
                return;
            };
            payload["compiler"] = options;
        }
        let res = if matches!(mode, "grid" | "new-table") {
            edit_table(payload, mode == "new-table", &ws, cx).await
        } else if matches!(
            mode,
            "cite" | "uncited" | "reference" | "doi-cite" | "doi-only"
        ) {
            citation_tool(mode, payload, &ws, cx).await
        } else if mode == "recovery" {
            recover_draft(payload, &ws, cx).await
        } else if mode.starts_with("tm-") {
            tinymist_tool(mode, payload, language_server, &ws, cx).await
        } else {
            #[cfg(unix)]
            if matches!(mode, "research" | "chemistry") {
                research_ui::show(mode, payload, &ws, cx).await
            } else {
                writing_portable::show(mode, payload, &ws, cx).await
            }
            #[cfg(not(unix))]
            writing_request(mode, payload).await
        };
        let result: Result<()> = async {
            let reply = res?;
            if matches!(mode, "tm-pin" | "tm-unpin")
                && let Some((_, buffer, _, path)) = &guard
            {
                ws.update_in(cx, |ws, win, cx| {
                    let pin = mode == "tm-pin";
                    let owner = cx.weak_entity();
                    let pins = &mut cx.global_mut::<DocumentPins>().0;
                    pins.retain(|(id, _)| {
                        id.entity_id() != owner.entity_id() && id.upgrade().is_some()
                    });
                    if pin && path_of(buffer, cx).as_ref() == Some(path) {
                        cx.global_mut::<DocumentPins>()
                            .0
                            .push((owner, buffer.downgrade()));
                        let current = ws.items_of_type::<Preview>(cx).next();
                        if let Some(view) = current {
                            view.update(cx, |v, cx| v.set_document(buffer.clone(), win, cx));
                        }
                    }
                })?;
            }
            if reply.is_null() {
                return anyhow::Ok(());
            }
            if mode == "research" && reply["research"].is_object() {
                let changes = RESEARCH
                    .into_iter()
                    .filter_map(|key| reply["research"][key].as_bool().map(|v| (key, v)))
                    .collect::<Vec<_>>();
                if !changes.is_empty() {
                    ws.update(cx, |_, cx| {
                        settings_ui::typst_features::set_research(changes, cx)
                    })?;
                }
            }
            if mode == "chemistry"
                && let Some(enabled) = reply["rdkit"].as_bool()
            {
                ws.update(cx, |_, cx| {
                    settings_ui::typst_features::set_rdkit(enabled, cx)
                })?;
            }
            if let Some(folder) = reply["directory"].as_str() {
                ws.update(cx, |_, cx| {
                    settings_ui::typst_features::add_font_directory(folder.to_owned(), cx)
                })?;
            } else if let Some(text) = reply["clipboard"].as_str() {
                ws.update(cx, |_, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned()))
                })?;
            } else if let Some(enabled) = reply["autosave"].as_bool() {
                if let Some((_, buffer, _, path)) = guard {
                    ws.update(cx, |_, cx| draft_timer(enabled, buffer, path, cx))?;
                }
            } else if let Some(target) = reply["pdf"].as_str() {
                let file = PathBuf::from(target);
                ensure!(
                    file.is_absolute()
                        && file
                            .extension()
                            .is_some_and(|s| s.eq_ignore_ascii_case("pdf")),
                    "Invalid PDF"
                );
                ws.update_in(cx, |ws, win, cx| {
                    let separate = cx.global::<Features>().pdf_window;
                    ReadingTab::open(ws, file, separate, win, cx);
                })?;
            } else if let Some(target) = reply["open"].as_str() {
                let path = PathBuf::from(target);
                ensure!(
                    path.is_absolute()
                        && path.extension().is_some_and(|e| matches!(
                            e.to_str(),
                            Some("typ" | "md" | "tex" | "qmd" | "markdown" | "png" | "svg")
                        )),
                    "Invalid document"
                );
                ws.update_in(cx, |ws, win, cx| {
                    ws.open_abs_path(path, Default::default(), win, cx)
                })?
                .await?;
            } else if let (Some((ed, buffer, version, path)), Some(edit)) =
                (guard, reply["text"].as_str())
            {
                let start = usize::try_from(reply["start"].as_u64().context("Invalid edit")?)?;
                let end = usize::try_from(reply["end"].as_u64().context("Invalid edit")?)?;
                ws.update_in(cx, |_, _, cx| {
                    let ed = ed.upgrade().context("Document closed")?;
                    let b = buffer.read(cx);
                    ensure!(
                        ed.read(cx).buffer().read(cx).as_singleton().as_ref() == Some(&buffer)
                            && b.file()
                                .and_then(|f| f.as_local())
                                .map(|f| f.abs_path(cx))
                                .as_ref()
                                == Some(&path)
                            && b.version() == version
                            && !b.has_conflict()
                            && !b.read_only()
                            && !ed.read(cx).read_only(cx),
                        "The document changed. Reopen the tool and review the current text."
                    );
                    ensure!(valid_edit_range(b, start, end), "Invalid edit range");
                    let header = if let Some(function) = reply["chemistry"].as_str() {
                        chemistry::import(&b.text(), start, function, false)?
                    } else {
                        String::new()
                    };
                    buffer.update(cx, |b, cx| {
                        if !header.is_empty() && start > 0 {
                            b.edit([(0..0, header), (start..end, edit.to_owned())], None, cx)
                        } else {
                            b.edit([(start..end, header + edit)], None, cx)
                        }
                    });
                    anyhow::Ok(())
                })??;
            }
            Ok(())
        }
        .await;
        if let Err(err) = result {
            ws.update(cx, |ws, cx| ws.show_error(err, cx)).ok();
        }
    })
    .detach();
}

pub(super) fn tools_init(cx: &mut App) {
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
        register_writing_actions(ws);
        tool!(InsertTable, "table");
        tool!(OptimizeImage, "image");
        tool!(DocumentOutline, "outline");
        macro_rules! preview_action {
            ($name:ty,$call:expr $(,$feature:ident)?) => {
                ws.register_action(|ws, _: &$name, win, cx| {
                    if stringify!($name)=="ReferenceList" && !ui::vez_i18n::option("panel") {return;}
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
    Pdf(Arc<saved_preview::Output>, String),
    Page(Arc<saved_preview::Output>, u32, u32),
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
                Ok(Self::Page(output, number, total))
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

pub(super) struct PrintedPage(Arc<saved_preview::Output>);
impl Render for PrintedPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .image_cache(gpui::retain_all("printed-page"))
            .id("typst-page")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .child(gpui::img(self.0.path.clone()).w_full().h_auto())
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
        file: Arc<saved_preview::Output>,
        index: u32,
        total: u32,
        cx: &mut Context<Self>,
    ) {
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
                    Ok(PrintedOutput::Page(file, index, total)) => {
                        p.failed = false;
                        p.mount_page(file, index, total, cx);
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

// Reading a paper doesn't replace the preview session or start a compiler.

// Explicitly enabled for a single open document. No per-keystroke observer.
#[derive(Default)]
struct DraftTimers(std::collections::BTreeMap<PathBuf, Task<()>>);
impl gpui::Global for DraftTimers {}
fn draft_timer(enabled: bool, buffer: Entity<Buffer>, path: PathBuf, cx: &mut Context<Workspace>) {
    if cx.try_global::<DraftTimers>().is_none() {
        cx.set_global(DraftTimers::default());
    }
    cx.global_mut::<DraftTimers>()
        .0
        .retain(|key, task| key != &path && !task.is_ready());
    if !enabled {
        return;
    }
    let buffer = buffer.downgrade();
    let file = path.clone();
    let task = cx.spawn(async move |ws, cx| {
        let mut last = None;
        loop {
            cx.background_executor()
                .timer(Duration::from_secs(60))
                .await;
            let Ok(Some((version, text))) = ws.update(cx, |ws, cx| {
                let b = buffer.upgrade()?;
                let value = b.read(cx);
                let version = value.version();
                if value.file()?.as_local()?.abs_path(cx) != file || value.len() > 8 * 1024 * 1024 {
                    return None;
                }
                let next = (value.is_dirty() && last.as_ref() != Some(&version))
                    .then(|| value.as_rope().clone());
                if next.is_some() {
                    workspace_root(ws.project(), &file, cx).ok()?;
                }
                Some((version, next))
            }) else {
                break;
            };
            if let Some(text) = text {
                let path = file.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let dir = writing_files::history_dir(&writing_data()?, &path);
                        writing_files::save(&dir, &text.to_string())
                    })
                    .await;
                match result {
                    Ok(_) => last = Some(version),
                    Err(e) => {
                        ws.update(cx, |ws, cx| ws.show_error(e, cx)).ok();
                        break;
                    }
                }
            }
        }
    });
    cx.global_mut::<DraftTimers>().0.insert(path, task);
}

pub(super) fn writing_data() -> Result<PathBuf> {
    #[cfg(windows)]
    let data =
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Missing user data directory")?)
            .join("ZedTypst");
    #[cfg(not(windows))]
    let data = paths::data_dir().join("vez");
    Ok(data)
}

async fn recover_draft(
    mut data: Value,
    ws: &WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<Value> {
    let ja = ui::vez_i18n::enabled();
    let file = PathBuf::from(data["file"].as_str().context("Missing document")?);
    let Value::String(text) = data["text"].take() else {
        anyhow::bail!("Missing text")
    };
    let dir = writing_files::history_dir(&writing_data()?, &file);
    let folder = dir.clone();
    let (paths, labels) = cx
        .background_spawn(async move {
            let paths = writing_files::drafts(&folder)?;
            let mut labels: Vec<String> = if ja {
                [
                    "下書きを保存",
                    "保存済みの原稿と比較",
                    "このセッション中は60秒ごとに下書きを保存",
                    "下書きの自動保存を停止",
                ]
            } else {
                [
                    "Save a local draft",
                    "Compare with the saved file",
                    "Save a draft every 60 seconds for this session",
                    "Stop saving drafts automatically",
                ]
            }
            .into_iter()
            .map(str::to_owned)
            .collect();
            for (i, path) in paths.iter().enumerate() {
                let time: chrono::DateTime<chrono::Utc> = path.metadata()?.modified()?.into();
                labels.push(format!(
                    "{}  {} UTC  #{}",
                    if ja { "復元" } else { "Restore" },
                    time.format("%Y-%m-%d %H:%M:%S"),
                    i + 1
                ));
            }
            anyhow::Ok((paths, labels))
        })
        .await?;
    let title = if ja {
        "このPCの下書き"
    } else {
        "Local drafts"
    };
    let answer = ws.update_in(cx, |ws, win, cx| {
        writing_picker::pick(ws, win, cx, title, labels)
    })?;
    let Ok(Some(index)) = answer.recv().await else {
        return Ok(Value::Null);
    };
    match index {
        0 | 2 => {
            cx.background_spawn(async move { writing_files::save(&dir, &text) })
                .await?;
            return Ok(if index == 0 {
                Value::Null
            } else {
                json!({"autosave":true})
            });
        }
        3 => return Ok(json!({"autosave":false})),
        _ => {}
    }
    let next = if index == 1 {
        file
    } else {
        paths[index - 4].clone()
    };
    let (current, next, changes) = cx
        .background_spawn(async move {
            let other = writing_files::read(&next)?;
            let changes = (text != other).then(|| writing_files::diff(&text, &other, ja));
            anyhow::Ok((text, other, changes))
        })
        .await?;
    let Some(changes) = changes else {
        cx.update(|win, cx| {
            drop(win.prompt(
                gpui::PromptLevel::Info,
                if ja {
                    "原稿に差分はありません。"
                } else {
                    "No differences."
                },
                None,
                &["OK"],
                cx,
            ));
        })?;
        return Ok(Value::Null);
    };
    let (confirm, decision) = smol::channel::bounded(1);
    report_window("draft", changes, Some(confirm), cx).await?;
    if decision.recv().await.is_err() {
        return Ok(Value::Null);
    }
    let end = current.len();
    cx.background_spawn(async move { writing_files::save(&dir, &current) })
        .await?;
    let mut reply = json!({"start":0,"end":end});
    reply["text"] = Value::String(next);
    Ok(reply)
}
