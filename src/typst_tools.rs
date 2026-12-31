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
    let [packages, cache] = compiler::package_paths(&options["typstExtraArgs"]);
    json!({"fonts":options["fontPaths"],"system":options["systemFonts"],"inputs":options["inputs"],
           "packagePath":packages,"packageCachePath":cache})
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

pub(super) fn run_editor_tool(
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
            let title = ui::vez_i18n::Message::FindHeading.text();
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
        let inserted = writing_native::image(&path, &root, &ws, cx).await;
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
                && path_of(&buffer, cx).as_ref() == Some(&path)
                && !buffer.read(cx).has_conflict()
                && !ed.read(cx).read_only(cx)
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
                let _ = win.prompt(
                    gpui::PromptLevel::Warning,
                    ui::vez_i18n::text(
                        "The document or selection changed. Image not inserted.",
                        "原稿または選択範囲が変わったため画像を挿入しませんでした。",
                    ),
                    Some(&text),
                    &["OK"],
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
                let ed = ws.item_for_action(win, cx).and_then(|item| {
                    item.act_as::<Editor>(cx).or_else(|| {
                        if matches!($mode, "writing" | "research" | "chemistry" | "tm-summary" | "tm-profile" | "tm-activity" | "tm-server" | "tm-ast" | "tm-cov" | "tm-test") {
                            item.downcast::<Preview>()?.read(cx).editor.upgrade()
                        } else {
                            None
                        }
                    })
                });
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
    let snapshot = b.text_snapshot();
    let version = b.version();
    if workspace_root(project, &path, cx).is_err() {
        return;
    }
    let parse =
        cx.background_spawn(
            async move { chemistry::import(&snapshot.text(), start + at, name, true) },
        );
    cx.spawn(async move |editor, cx| {
        let Ok(header) = parse.await else { return };
        if header.is_empty() {
            return;
        }
        editor
            .update(cx, |editor, cx| {
                let current = buffer.read(cx);
                if ui::vez_i18n::option("chemistry")
                    && !editor.read_only(cx)
                    && editor.buffer().read(cx).as_singleton().as_ref() == Some(&buffer)
                    && current.version() == version
                    && !current.has_conflict()
                    && !current.read_only()
                    && path_of(&buffer, cx).as_ref() == Some(&path)
                {
                    buffer.update(cx, |b, cx| b.edit([(0..0, header)], None, cx));
                }
            })
            .ok();
    })
    .detach();
}

pub(super) fn sheet_paste(
    editor: &mut Editor,
    raw: &str,
    has_image: bool,
    win: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<()> {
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
    if buffer.read(cx).len() > 8 * 1024 * 1024 || !sheet::from_sheet() {
        return None;
    }
    if !table {
        editor.insert(raw, win, cx);
        return Some(());
    }
    let snap = editor.display_snapshot(cx);
    let range = editor
        .selections
        .newest::<editor::MultiBufferOffset>(&snap)
        .range();
    let b = buffer.read(cx);
    let at = range.start.0;
    if !range.is_empty() || b.has_conflict() || b.read_only() {
        editor.insert(raw, win, cx);
        return Some(());
    }
    let snapshot = b.text_snapshot();
    let version = b.version();
    let anchor = editor.selections.newest_anchor().clone();
    let raw = raw.to_owned();
    let task = cx.background_spawn(async move {
        if writing_table::blank_markup(&snapshot.text(), at)
            && let Some(code) = writing_table::from_sheet(&raw)
        {
            code
        } else {
            raw
        }
    });
    cx.spawn_in(win, async move |editor, cx| {
        let code = task.await;
        editor
            .update_in(cx, |ed, win, cx| {
                if ed.buffer().read(cx).as_singleton().as_ref() == Some(&buffer)
                    && buffer.read(cx).version() == version
                    && !buffer.read(cx).has_conflict()
                    && !ed.read_only(cx)
                    && ed.selections.count() == 1
                    && ed.selections.newest_anchor() == &anchor
                {
                    ed.insert(&code, win, cx);
                } else {
                    let _ = win.prompt(
                        gpui::PromptLevel::Warning,
                        ui::vez_i18n::text(
                            "The document or selection changed. Paste again.",
                            "原稿または選択範囲が変わりました。もう一度貼り付けてください。",
                        ),
                        None,
                        &["OK"],
                        cx,
                    );
                }
            })
            .ok();
    })
    .detach();
    Some(())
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

pub(super) fn writing_command(
    ws: &mut Workspace,
    ed: Option<Entity<Editor>>,
    mode: &'static str,
    win: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if mode == "writing" {
        return writing_picker::open_catalog(ws, ed, false, win, cx);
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
                .context(ui::vez_i18n::Message::OpenMain.text())?;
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
    if mode == "paste" {
        let image = cx.read_from_clipboard().and_then(|item| {
            item.into_entries().find_map(|entry| match entry {
                gpui::ClipboardEntry::Image(image) if !image.bytes.is_empty() => Some(image),
                _ => None,
            })
        });
        if let (Some(ed), Some(image)) = (ed, image) {
            if !ed.update(cx, |ed, cx| {
                writing_native::paste_figure(ed, image, win, cx)
            }) {
                ws.show_error(
                    anyhow::anyhow!(
                        "{}",
                        writing_ui::writing_label(
                            "Open an editable local Typst file.",
                            "編集可能なローカルの Typst 原稿を開いてください。"
                        )
                    ),
                    cx,
                );
            }
        } else {
            ws.show_error(
                anyhow::anyhow!(
                    "{}",
                    writing_ui::writing_label(
                        "Copy an image first.",
                        "先に画像をコピーしてください。"
                    )
                ),
                cx,
            );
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
    let feature = match mode {
        "rdkit" | "chemistry" => Some(mode),
        _ => tool_catalog::research_features().find(|&id| id == mode),
    };
    let mut mode = match feature {
        Some("rdkit" | "chemistry") => "chemistry",
        Some(_) => "research",
        None => mode,
    };
    let mut selection = None;
    let mut discovery = None;
    let mut preferred = None;
    let mut writing_snapshot = None;
    let mut source_snapshot = None;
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
        let calculation = matches!(mode, "chemistry" | "research");
        if calculation
            && !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("typ"))
        {
            ws.show_error(
                anyhow::anyhow!(
                    "{}",
                    ui::vez_i18n::text(
                        "Open a Typst document first.",
                        "先に Typst 原稿を開いてください。"
                    )
                ),
                cx,
            );
            return;
        }
        // For editor-native insertions retain only byte offsets and one character
        // of context. Do not copy large manuscripts into picker requests.
        let insertion = matches!(mode, "tm-label" | "tm-symbol" | "tm-font" | "tm-insert");
        let text = match mode {
            "tm-summary" => true,
            "export" | "present" | "external" => false,
            _ => !tinymist,
        };
        if insertion || text || matches!(mode, "tm-ast" | "tm-ansi") {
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
            if insertion {
                payload["start"] = json!(start);
                payload["end"] = json!(end);
                if mode == "tm-label" {
                    payload["afterAt"] = json!(b.reversed_chars_at(start).next() == Some('@'));
                }
            } else if matches!(
                mode,
                "math" | "fix" | "notes" | "links" | "review" | "spell"
            ) {
                writing_snapshot = Some((b.text_snapshot(), start, end));
                payload["start"] = json!(start);
                payload["end"] = json!(end);
            } else if calculation {
                if feature.is_none()
                    && !research_inputs::starts_block(
                        b.text_for_range(start..end).flat_map(str::chars),
                    )
                {
                    return writing_picker::open_catalog(ws, Some(ed), true, win, cx);
                }
                let newline = start < end && b.reversed_chars_at(end).next() == Some('\n');
                let region = research_selection::Selection::capture(
                    start..end,
                    b.reversed_chars_at(start),
                    b.chars_at(end),
                    newline,
                    mode == "chemistry",
                );
                let original = b.text_for_range(region.sent.clone()).collect::<String>();
                mode = match region.request(original, feature, &mut payload) {
                    Ok(backend) => backend,
                    Err(err) => {
                        ws.show_error(err, cx);
                        return;
                    }
                };
                if mode == "research" {
                    for key in tool_catalog::research_features() {
                        payload["research"][key] = json!(ui::vez_i18n::option(key));
                    }
                }
                payload["rdkit"] = json!(ui::vez_i18n::option("rdkit"));
                payload["chemistryFolder"] = json!(ui::vez_i18n::image_folder());
                payload["chemistryAtRoot"] = json!(ui::vez_i18n::option("paste-project"));
                selection = Some(region);
            } else if text {
                let start = if let Some(raw) = pasted {
                    let Some(from) = end.checked_sub(raw.len()) else {
                        return;
                    };
                    if start != end
                        || !valid_edit_range(b, from, end)
                        || !b
                            .text_for_range(from..end)
                            .flat_map(str::bytes)
                            .eq(raw.bytes())
                        || b.has_conflict()
                        || b.read_only()
                    {
                        return;
                    }
                    from
                } else {
                    start
                };
                payload["start"] = json!(start);
                payload["end"] = json!(end);
                source_snapshot = Some(b.text_snapshot());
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
        // Only operations that inspect or update other project files need
        // to walk all open buffers. Keep the guard for shared figures and BibTeX.
        if matches!(
            mode,
            "tm-profile"
                | "tm-test"
                | "tm-cov"
                | "export"
                | "external"
                | "present"
                | "cite"
                | "reference"
                | "uncited"
                | "doi-cite"
                | "doi-only"
                | "research"
                | "chemistry"
        ) {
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
        if let Some(snapshot) = source_snapshot {
            payload["text"] =
                Value::String(cx.background_spawn(async move { snapshot.text() }).await);
        }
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
        if mode == "tm-summary" {
            // Root discovery may have selected a different document. Never
            // attach a chapter's or a stopped preview's metrics to it.
            if let Some(file) = payload["main"]
                .as_str()
                .or_else(|| payload["file"].as_str())
                && let Ok(Some((elapsed, pages))) = ws.update(cx, |ws, cx| {
                    ws.items_of_type::<Preview>(cx).find_map(|v| {
                        let p = v.read(cx);
                        let info = &p.compilation;
                        (p.mode == Mode::Live
                            && info.state == "compileSuccess"
                            && path_of(&p.root, cx).as_deref() == Some(std::path::Path::new(file)))
                        .then_some((info.elapsed, info.counts.map(|(_, _, pages)| pages)))
                    })
                })
            {
                payload["elapsed"] = json!(elapsed);
                payload["page"] = json!(pages);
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
        let res =
            if mode == "new" {
                writing_native::new_document(&ws, cx).await
            } else if matches!(mode, "grid" | "new-table") {
                edit_table(payload, mode == "new-table", &ws, cx).await
            } else if matches!(
                mode,
                "cite" | "uncited" | "reference" | "doi-cite" | "doi-only"
            ) {
                citation_tool(mode, payload, &ws, cx, |cx| {
                    guard
                        .as_ref()
                        .is_some_and(|(editor, buffer, version, path)| {
                            let b = buffer.read(cx);
                            editor.upgrade().is_some_and(|e| {
                                !e.read(cx).read_only(cx)
                                    && e.read(cx).buffer().read(cx).as_singleton().as_ref()
                                        == Some(buffer)
                            }) && b
                                .file()
                                .and_then(|f| f.as_local())
                                .map(|f| f.abs_path(cx))
                                .as_ref()
                                == Some(path)
                                && &b.version() == version
                                && !b.has_conflict()
                                && !b.read_only()
                        })
                })
                .await
            } else if let Some((snap, start, end)) = writing_snapshot {
                // Keep the UI path independent of the cost of scanning a chapter.
                // Edits are still checked against the exact captured version below.
                let prepared = cx
                    .background_spawn(async move {
                        match mode {
                            "fix" => {
                                let (line, at) = writing_corrections::line(
                                    snap.reversed_chars_at(start),
                                    snap.chars_at(start),
                                )?;
                                let labels = if writing_corrections::needs_labels(&line, at) {
                                    writing_corrections::labels(
                                        std::path::Path::new(
                                            payload["root"].as_str().context("No folder")?,
                                        ),
                                        std::path::Path::new(
                                            payload["file"].as_str().context("Missing document")?,
                                        ),
                                        payload["main"].as_str().map(std::path::Path::new),
                                        &snap.text(),
                                    )?
                                } else {
                                    Default::default()
                                };
                                payload["suggestions"] = Value::Array(
                                    writing_corrections::suggest(&line, at, start - at, &labels),
                                );
                            }
                            "math" => {
                                let selected = snap.text_for_range(start..end).collect::<String>();
                                let inline = writing_formula::inside_math(
                                    snap.text_for_range(0..start).flat_map(str::chars),
                                );
                                payload["text"] =
                                    Value::String(writing_formula::convert(&selected, inline)?);
                            }
                            "notes" | "spell" if mode == "notes" || start != end => {
                                payload["text"] =
                                    Value::String(snap.text_for_range(start..end).collect());
                            }
                            _ => {
                                if mode == "spell" {
                                    payload["start"] = json!(0);
                                }
                                payload["text"] = Value::String(snap.text());
                            }
                        }
                        anyhow::Ok(payload)
                    })
                    .await;
                match prepared {
                    Ok(input) => writing_portable::show(mode, input, &ws, cx).await,
                    Err(error) => Err(error),
                }
            } else if matches!(mode, "export" | "external") {
                writing_portable::show(mode, payload, &ws, cx).await
            } else if mode == "recovery" {
                recover_draft(payload, &ws, cx).await
            } else if mode.starts_with("tm-") {
                tinymist_tool(mode, payload, language_server, &ws, cx).await
            } else if matches!(mode, "research" | "chemistry") {
                research_ui::show(mode, payload, &ws, cx).await
            } else {
                writing_portable::show(mode, payload, &ws, cx).await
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
                        && path.extension().is_some_and(|e| [
                            "typ", "md", "mdx", "mdc", "mdwn", "tex", "qmd", "markdown", "png",
                            "svg"
                        ]
                        .iter()
                        .any(|ext| e.eq_ignore_ascii_case(ext))),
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
                let block = reply["inputs"].is_object();
                let (start, end) = if let Some(region) = &selection {
                    let range = region.edit(start..end, block)?;
                    (range.start, range.end)
                } else {
                    (start, end)
                };
                let header = if let Some(function) = reply["chemistry"].as_str() {
                    let function = function.to_owned();
                    let snapshot = ws.update(cx, |_, cx| buffer.read(cx).text_snapshot())?;
                    cx.background_spawn(async move {
                        chemistry::import(&snapshot.text(), start, &function, false)
                    })
                    .await?
                } else {
                    String::new()
                };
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
                    let wrapped;
                    let edit = if let Some(region) = &selection
                        && block
                    {
                        wrapped = research_inputs::wrap(&reply["inputs"], edit, region.newline)?;
                        wrapped.as_str()
                    } else {
                        edit
                    };
                    buffer.update(cx, |b, cx| {
                        // A delayed lookup must not swallow the paste or subsequent typing in Undo.
                        b.finalize_last_transaction();
                        if !header.is_empty() && start > 0 {
                            b.edit([(0..0, header), (start..end, edit.to_owned())], None, cx)
                        } else {
                            b.edit([(start..end, header + edit)], None, cx)
                        };
                        b.finalize_last_transaction();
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
