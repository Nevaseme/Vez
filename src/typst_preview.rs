use std::{
    cell::Cell,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, ensure};
use editor::{Editor, EditorEvent};
use gpui::{
    App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, Pixels, Subscription, Task,
    WeakEntity, Window, actions, canvas,
};
use language::Buffer;
use lsp::{LanguageServer, LanguageServerName};
use project::Project;
use serde_json::{Value, json};
use settings_ui::typst_features::Features;
use ui::prelude::*;
use util::ResultExt as _;
use workspace::{Workspace, item::Item};

#[path = "chemistry.rs"]
mod chemistry;
#[path = "live_pages.rs"]
mod live_pages;
#[path = "live_preview.rs"]
mod live_preview;
#[path = "figures.rs"]
mod figures;
#[path = "manuscript.rs"]
mod manuscript;
#[path = "preview_root.rs"]
mod preview_root;
#[path = "compile_report.rs"]
mod compile_report;
#[path = "document_report.rs"]
mod document_report;
#[path = "preview_platform.rs"]
mod preview_platform;
use preview_platform::executable;
#[path = "server_activity.rs"]
mod server_activity;
#[path = "typst_dap.rs"]
mod typst_dap;
#[path = "update_schedule.rs"]
mod update_schedule;
#[path = "updates.rs"]
pub(crate) mod updates;
use live_pages::CursorSync;
use live_preview::Live;

actions!(
    typst,
    [
        /// Open a live Tinymist preview alongside the current Typst source.
        OpenPreviewToTheSide,
        /// Preview only the selected file, even if it belongs to another document.
        PreviewCurrentFile,
        /// Choose and remember the document previewed for this chapter.
        ChoosePreviewDocument,
        /// Find figures, tables, equations and their references.
        ReferenceList,
        /// Check references, diagnostics, TODOs and empty pages.
        CheckDocument,
        /// Reveal the current source location without changing Follow.
        RevealInPreview,
        /// Save the current compiled Live document, including unsaved edits.
        SavePreviewPdf,
        /// Toggle source cursor tracking in this workspace's Typst preview.
        TogglePreviewSync,
        /// Start a fresh preview using the current Tinymist server.
        RefreshPreview,
        /// Move the existing preview to a separate window, or dock it.
        TogglePreviewWindow,
        /// Build a searchable PDF from saved files.
        PreviewPdf,
        /// Edit the Typst source from a compiled PDF (Preview).
        EditPdf,
        /// Build a draft PDF with placeholders for heavy figures.
        PreviewDraft,
        /// Switch between a one-shot compiler and the live server.
        ToggleLowMemory,
        /// Insert a table from the grid, clipboard, CSV or TSV.
        InsertTable,
        /// Optimize an image and insert a reference to its copy.
        OptimizeImage,
        /// Navigate the saved manuscript, including its chapters.
        DocumentOutline
    ]
);

actions!(
    vez,
    [
        OpenUserGuide,
        OpenFeatureGuide,
        OpenActionReference,
        OpenCommandReference,
        OpenSettingsReference
    ]
);

pub(crate) fn manual_menu() -> gpui::MenuItem {
    use gpui::{Menu, MenuItem};
    let label = |en, ja| if ui::vez_i18n::enabled() { ja } else { en };
    MenuItem::submenu(Menu::new(label("Vez manual", "Vez マニュアル")).items([
        MenuItem::action(label("Getting started", "基本操作"), OpenUserGuide),
        MenuItem::action(label("Features", "機能ガイド"), OpenFeatureGuide),
        MenuItem::action(
            label("Editor actions", "エディタの操作一覧"),
            OpenActionReference,
        ),
        MenuItem::action(
            label("Command line", "コマンドライン"),
            OpenCommandReference,
        ),
        MenuItem::action(label("Settings", "設定一覧"), OpenSettingsReference),
    ]))
}

pub fn init(cx: &mut App) {
    cx.on_action(|_: &OpenUserGuide, cx| updates::open_manual("guide", cx))
        .on_action(|_: &OpenFeatureGuide, cx| updates::open_manual("features", cx))
        .on_action(|_: &OpenActionReference, cx| updates::open_manual("actions", cx))
        .on_action(|_: &OpenCommandReference, cx| updates::open_manual("commands", cx))
        .on_action(|_: &OpenSettingsReference, cx| updates::open_manual("settings", cx));
    Features::init(cx);
    let features = *cx.global::<Features>();
    cx.set_global(editor::hover_popover::SheetPaste(sheet_paste, figures::chart_png));
    cx.set_global(editor::hover_popover::DoiPaste(doi_paste));
    cx.set_global(editor::hover_popover::PreviewDoubleClick(
        source_double_click,
    ));
    cx.set_global(CompileObservers::default());
    cx.set_global(DocumentPins::default());
    cx.set_global(project_panel::VezExport(export_saved_file));
    cx.set_global(settings_ui::typst_features::FolderPrompt(|text, cx| {
        cx.spawn(async move |_| {
            let reply = writing_request(
                "folder-rule",
                json!({"text":text,"japanese":ui::vez_i18n::enabled()}),
            )
            .await
            .ok()?;
            reply["folder"].as_str().map(str::to_owned)
        })
    }));
    init_chemistry(cx);
    update_edit_command(cx);
    cx.observe_global::<Features>(update_edit_command).detach();
    let menu_options = |f: &Features| {
        (
            f.pdf_window,
            f.japanese_ui,
            ui::vez_i18n::option("profile"),
            ui::vez_i18n::option("template"),
        )
    };
    let mut menu_preferences = menu_options(&features);
    cx.observe_global::<Features>(move |cx| {
        let prefs = cx.global::<Features>();
        if menu_options(prefs) != menu_preferences {
            menu_preferences = menu_options(prefs);
            let menus = crate::zed::app_menus(cx);
            cx.set_menus(menus);
        }
    })
    .detach();
    typst_dap::init(cx);
    #[cfg(windows)]
    schedule_updates(cx);
    cx.set_global(editor::hover_popover::ReferencePreview(
        reference_hover,
        redirect_generated,
    ));
    workspace::register_serializable_item::<Preview>(cx);
    workspace::register_project_item::<ReadingTab>(cx);
    cx.observe_new(|workspace: &mut Workspace, window, _cx| {
        let Some(window) = window else { return };
        let owner = _cx.weak_entity();
        let status = _cx.new(|cx: &mut Context<DocumentStatus>| {
            cx.observe_global::<Features>(|_, cx| cx.notify()).detach();
            DocumentStatus(owner)
        });
        workspace
            .status_bar()
            .update(_cx, |bar, cx| bar.add_left_item(status, window, cx));
        workspace.register_action(|ws, _: &OpenPreviewToTheSide, window, cx| {
            if let Some(editor) = ws
                .item_for_action(window, cx)
                .and_then(|item| item.act_as::<Editor>(cx))
            {
                open(ws, editor, window, cx);
            }
        });
        workspace.register_action(|ws, _: &ChoosePreviewDocument, window, cx| {
            if let Some(ed) = ws
                .item_for_action(window, cx)
                .and_then(|item| item.act_as::<Editor>(cx))
                .or_else(|| {
                    ws.items_of_type::<Preview>(cx)
                        .next()?
                        .read(cx)
                        .editor
                        .upgrade()
                })
                && let Some(file) = source(&ed, cx)
            {
                choose_document(ws, ed, file, window, cx);
            }
        });
        workspace.register_action(|ws, _: &PreviewCurrentFile, window, cx| {
            if let Some(editor) = ws
                .item_for_action(window, cx)
                .and_then(|item| item.act_as::<Editor>(cx))
                && let Some(file) = source(&editor, cx)
            {
                open_document(ws, editor, file, window, cx);
            }
        });
        workspace.register_action(|ws, _: &TogglePreviewSync, _, cx| {
            let existing = ws.items_of_type::<Preview>(cx).next();
            if let Some(view) = existing {
                view.update(cx, |this, cx| this.toggle(cx));
            }
        });
        workspace.register_action(|ws, _: &RefreshPreview, window, cx| {
            let existing = ws.items_of_type::<Preview>(cx).next();
            if let Some(view) = existing {
                view.update(cx, |this, cx| this.restart(window, cx));
            }
        });
    })
    .detach();
    tools_init(cx);
}

#[cfg(not(windows))]
fn integrated_paths() -> Option<&'static (PathBuf, PathBuf)> {
    None
}

// Only program files move. Profiles and the restore record stay per user.
#[cfg(windows)]
fn program_dir(root: &std::path::Path) -> PathBuf {
    let custom = std::fs::read(root.join("state.json"))
        .or_else(|_| {
            std::fs::read(
                root.with_file_name("ZedTypstRecovery")
                    .join("integration.json"),
            )
        })
        .ok()
        .and_then(|data| serde_json::from_slice::<Value>(&data).ok())
        .and_then(|state| state.get("installDir")?.as_str().map(PathBuf::from));
    custom
        .filter(|dir| {
            matches!(dir.components().next(), Some(std::path::Component::Prefix(p))
            if matches!(p.kind(), std::path::Prefix::Disk(_)))
                && dir.is_absolute()
                && dir.file_name().is_some()
                && !dir
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
        })
        .unwrap_or_else(|| root.to_owned())
}

// The executable, tools and profile must refer to a single integration record.
#[cfg(windows)]
fn integrated_paths() -> Option<&'static (PathBuf, PathBuf)> {
    static SLOT: std::sync::OnceLock<Option<(PathBuf, PathBuf)>> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| {
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        let root = local.join("ZedTypst");
        // Keep the official profile isolated even if Manager was removed.
        let bytes = std::fs::read(root.join("integration.json"))
            .or_else(|_| std::fs::read(local.join("ZedTypstRecovery").join("integration.json")))
            .ok()?;
        let config: Value = serde_json::from_slice(&bytes).ok()?;
        let expected = config
            .get("executable")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| local.join("Programs").join("Zed").join("Zed.exe"));
        if !std::env::current_exe()
            .ok()?
            .as_os_str()
            .eq_ignore_ascii_case(expected.as_os_str())
        {
            return None;
        }
        let slot = config.get("slot")?.as_str()?;
        if slot.len() != 16 || !slot.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let profile = match config.get("profile").and_then(Value::as_str) {
            Some(id) if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) => {
                root.join("profiles").join(id)
            }
            _ => root.join("data"), // Legacy and repaired installations.
        };
        Some((program_dir(&root).join("versions").join(slot), profile))
    })
    .as_ref()
}

fn integrated_slot() -> Option<PathBuf> {
    integrated_paths().map(|p| p.0.clone())
}

pub fn managed_profile() -> Option<String> {
    Some(integrated_paths()?.1.to_str()?.to_owned())
}

// Use an editor default, so an explicit user choice wins and the bundled
// binary path never gets written into the official editor's settings.
pub fn init_settings(cx: &mut App) {
    let mut options = json!({"settings":{"exportPdf":"never","compileStatus":"enable"}});
    if let Some((slot, _)) = integrated_paths() {
        let binary = executable(&slot.join("runtime"), "tinymist");
        options["binary"] = json!({"path":binary,"arguments":["lsp"]});
    }
    let defaults = settings::default_settings().replacen(
        "\"lsp\": {",
        &format!("\"lsp\": {{\"tinymist\": {options},"),
        1,
    );
    let store = settings::SettingsStore::new(cx, &defaults);
    cx.set_global(store);
    settings::SettingsStore::observe_active_settings_profile_name(cx).detach();
}

fn application_dir() -> std::io::Result<PathBuf> {
    if let Some(slot) = integrated_slot() {
        return Ok(slot.join("app"));
    }
    let mut path = std::env::current_exe()?;
    path.pop();
    Ok(path)
}

// One timer per editor process, never one per window or preview. Only a
// managed installation can opt in. The updater rechecks consent and the lock.
#[cfg(windows)]
fn schedule_updates(cx: &mut App) {
    let integrated = integrated_slot();
    if integrated.is_none()
        && std::env::var_os("ZED_TYPST_MANAGED").as_deref() != Some(std::ffi::OsStr::new("1"))
    {
        return;
    }
    let (Ok(exe), Some(local)) = (std::env::current_exe(), std::env::var_os("LOCALAPPDATA")) else {
        return;
    };
    let root = PathBuf::from(local).join("ZedTypst");
    let programs = program_dir(&root);
    let Some(slot) = integrated
        .as_deref()
        .or_else(|| exe.parent().and_then(|p| p.parent()))
    else {
        return;
    };
    if !slot.parent().is_some_and(|p| {
        p.as_os_str()
            .eq_ignore_ascii_case(programs.join("versions").as_os_str())
    }) || !slot
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return;
    }
    let manager = programs.join("Zed-Typst-Manager.exe");
    updates::init(&root, &manager, slot, integrated.is_some(), cx);
    if integrated.is_some() {
        let path = manager.clone();
        let base = root.clone();
        cx.on_app_quit(move |_| {
            let base = base.clone();
            let path = path.clone();
            async move {
                if base.join("pending").is_file() && !updates::handoff() {
                    util::command::new_command(path)
                        .current_dir(base)
                        .arg("--finish")
                        .spawn()
                        .log_err();
                }
            }
        })
        .detach();
    }
    cx.spawn(async move |cx| {
        let mut first = true;
        loop {
            let base = root.clone();
            let delay = cx
                .background_executor()
                .spawn(async move { update_schedule::delay(&base, first) })
                .await;
            first = false;
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            if !manager.is_file() {
                break;
            }
            if let Some(task) = cx.update(updates::automatic) {
                task.await;
            }
        }
    })
    .detach();
}

fn path_of(buffer: &Entity<Buffer>, cx: &App) -> Option<PathBuf> {
    let path = buffer.read(cx).file()?.as_local()?.abs_path(cx);
    path.extension()?
        .eq_ignore_ascii_case("typ")
        .then_some(path)
}

fn source_double_click(editor: &Editor, cx: &Context<Editor>) -> Option<Box<dyn FnOnce(&mut App)>> {
    use settings::VezDoubleClick;
    let action = cx.global::<Features>().source_double_click;
    if action == VezDoubleClick::SelectWord {
        return None;
    }
    path_of(&editor.buffer().read(cx).as_singleton()?, cx)?;
    let clicked = cx.weak_entity();
    let preview = editor
        .workspace()?
        .read(cx)
        .items_of_type::<Preview>(cx)
        .find(|item| {
            let p = item.read(cx);
            p.mode == Mode::Live
                && p.session.is_some()
                && p.editor == clicked
                && p.live
                    .as_ref()
                    .is_some_and(|view| view.read(cx).can_reveal())
        })?;
    Some(Box::new(move |cx| {
        preview.update(cx, |p, cx| {
            if p.editor != clicked || p.mode != Mode::Live {
                return;
            }
            if action == VezDoubleClick::ResumeFollow && !p.follow {
                p.toggle_with_sync(CursorSync::DoubleClick, cx);
            } else {
                p.sync_cursor(CursorSync::DoubleClick, cx);
            }
        });
    }))
}

fn source(editor: &Entity<Editor>, cx: &App) -> Option<Entity<Buffer>> {
    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
    path_of(&buffer, cx)?;
    Some(buffer)
}

pub fn is_typst(editor: &Entity<Editor>, cx: &App) -> bool {
    source(editor, cx).is_some()
}

#[derive(Default)]
struct DocumentPins(Vec<(WeakEntity<Workspace>, WeakEntity<Buffer>)>);
impl gpui::Global for DocumentPins {}
fn pinned_document(cx: &Context<Workspace>) -> Option<Entity<Buffer>> {
    let id = cx.entity_id();
    cx.global::<DocumentPins>()
        .0
        .iter()
        .find(|(owner, _)| owner.entity_id() == id)
        .and_then(|(_, b)| b.upgrade())
}

pub fn open(
    ws: &mut Workspace,
    editor: Entity<Editor>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(root) = source(&editor, cx) else {
        return;
    };
    if let Some(pinned) = pinned_document(cx)
        && let Some(path) = path_of(&root, cx)
        && let Ok(base) = workspace_root(ws.project(), &path, cx)
        && path_of(&pinned, cx).is_some_and(|p| p.starts_with(&base))
    {
        open_document(ws, editor, pinned, window, cx);
        return;
    }
    if !discover_root(ws, editor.clone(), root.clone(), window, cx, None, false) {
        open_document(ws, editor, root, window, cx);
    }
}

fn choose_document(
    ws: &mut Workspace,
    editor: Entity<Editor>,
    file: Entity<Buffer>,
    win: &mut Window,
    cx: &mut Context<Workspace>,
) {
    ws.activate_item(&editor, false, false, win, cx);
    win.focus(&editor.focus_handle(cx), cx);
    if !discover_root(ws, editor.clone(), file.clone(), win, cx, None, true) {
        open_document(ws, editor, file, win, cx);
    }
}

fn open_document(
    ws: &mut Workspace,
    editor: Entity<Editor>,
    root: Entity<Buffer>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let preview = ws.items_of_type::<Preview>(cx).next();
    if let Some(preview) = preview {
        preview.update(cx, |this, cx| {
            this.watch(&editor, window, cx);
            this.set_document(root, window, cx);
        });
        ws.activate_item(&preview, false, false, window, cx);
        window.focus(&editor.focus_handle(cx), cx);
        return;
    }
    let Some(origin) = ws.pane_for_item_id(editor.entity_id()) else {
        return;
    };
    let pane = ws.adjacent_pane_of(&origin, window, cx);
    let workspace = cx.entity();
    let project = ws.project().clone();
    let view =
        cx.new(|cx| Preview::new(workspace, project, root, editor.clone(), window, cx, None));
    pane.update(cx, |pane, cx| {
        pane.add_item(Box::new(view), false, false, None, window, cx)
    });
    // Creating a split focuses its new pane. Keep typing and LSP showDocument
    // in the original pane so jumping to an include keeps the preview visible.
    cx.defer_in(window, move |_, window, cx| {
        window.focus(&editor.focus_handle(cx), cx);
    });
}

async fn command(
    server: &LanguageServer,
    name: &str,
    arguments: Vec<Value>,
) -> Result<Option<Value>> {
    server
        .request::<lsp::request::ExecuteCommand>(
            lsp::ExecuteCommandParams {
                command: name.to_owned(),
                arguments,
                ..Default::default()
            },
            Duration::from_secs(15),
        )
        .await
        .into_response()
}

#[derive(Clone)]
struct Session {
    server: Arc<LanguageServer>,
    id: String,
}

impl Session {
    async fn start(
        &self,
        path: PathBuf,
        save_only: bool,
        partial: bool,
        slide: bool,
    ) -> Result<u16> {
        let result = command(
            &self.server,
            "tinymist.doStartPreview",
            vec![json!([
                "--task-id",
                self.id,
                "--data-plane-host",
                "127.0.0.1:0",
                "--refresh-style",
                if save_only { "on-save" } else { "on-type" },
                "--preview-mode",
                if slide { "slide" } else { "document" },
                "--partial-rendering",
                if partial { "true" } else { "false" },
                path
            ])],
        )
        .await?
        .context("Tinymist returned no preview address")?;
        let (primary, alternate) = ("dataPlanePort", "staticServerPort");
        let port = result[primary]
            .as_u64()
            .or_else(|| result[alternate].as_u64())
            .and_then(|n| u16::try_from(n).ok())
            .context("Invalid Tinymist preview address")?;
        ensure!(port != 0, "Missing Tinymist preview port");
        Ok(port)
    }

    fn stop(self, cx: &mut App) {
        cx.spawn(async move |_| {
            command(&self.server, "tinymist.doKillPreview", vec![json!(self.id)])
                .await
                .log_err();
        })
        .detach();
    }

    async fn scroll(&self, path: &PathBuf, pos: lsp::Position) {
        command(
            &self.server,
            "tinymist.scrollPreview",
            vec![
                json!(self.id),
                json!({
                    "event": "panelScrollTo", "filepath": path, "line": pos.line, "character": pos.character
                }),
            ],
        )
        .await
        .log_err();
    }
}

struct Preview {
    focus: FocusHandle,
    research: Research,
    root: Entity<Buffer>,
    root_registration: Option<project::lsp_store::OpenLspBufferHandle>,
    project: Entity<Project>,
    workspace: WeakEntity<Workspace>,
    editor: WeakEntity<Editor>,
    selection: Option<Subscription>,
    sync_task: Option<Task<()>>,
    idle_task: Option<Task<()>>,
    sleeping: bool,
    bookmark: Option<live_pages::Bookmark>,
    exporting: bool,
    export_when_ready: bool,
    session: Option<Session>,
    mapping_port: u16,
    mapping_reply: Option<smol::channel::Sender<pdf_source::SourcePoint>>,
    live: Option<Entity<Live>>,
    generation: u64,
    status: SharedString,
    failed: bool,
    follow: bool,
    preferences: Features,
    slides: bool,
    browsing: bool,
    compilation: CompileInfo,
    reverse_jump: Option<Instant>,
    mode: Mode,
    light: Option<project::lsp_store::OpenLspBufferHandle>,
    page: u32,
    page_origin: u32,
    pages: u32,
    raster: Option<Entity<PrintedPage>>,
    pdf_job: Option<Task<()>>,
    pdf_pending: bool,
    pdf_note: Option<SharedString>,
    floating: Option<gpui::WindowHandle<Floating>>,
    moving: bool,
    saves: Option<Subscription>,
}

impl Preview {
    fn new(
        workspace: Entity<Workspace>,
        project: Entity<Project>,
        root: Entity<Buffer>,
        editor: Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
        restored: Option<(String, bool, Option<live_pages::Bookmark>)>,
    ) -> Self {
        let features = *cx.global::<Features>();
        let reopening = restored.is_some();
        let (mode, follow, bookmark) =
            restored.unwrap_or_else(|| ("live".into(), features.follow, None));
        let follow = features.always_follow || (follow && features.follow);
        let mode = match mode.as_str() {
            "pdf" => Mode::Pdf,
            "draft" if features.draft => Mode::Draft,
            "edit" if features.edit_pdf => Mode::Edit,
            "edit" => Mode::Pdf,
            _ => Mode::Live,
        };
        let mut this = Self {
            focus: cx.focus_handle(),
            research: Research::default(),
            root_registration: None,
            root,
            project: project.clone(),
            workspace: workspace.downgrade(),
            editor: editor.downgrade(),
            selection: None,
            sync_task: None,
            idle_task: None,
            sleeping: reopening,
            bookmark,
            exporting: false,
            export_when_ready: false,
            session: None,
            mapping_port: 0,
            mapping_reply: None,
            live: None,
            generation: 0,
            status: "".into(),
            failed: false,
            follow,
            preferences: features,
            slides: false,
            browsing: false,
            compilation: CompileInfo::default(),
            reverse_jump: None,
            mode,
            light: None,
            page: 1,
            page_origin: 1,
            pages: 1,
            raster: None,
            pdf_job: None,
            pdf_pending: false,
            pdf_note: None,
            floating: None,
            moving: false,
            saves: None,
        };
        this.watch(&editor, window, cx);
        if reopening {
            let view = cx.weak_entity();
            let ws = workspace.downgrade();
            window.on_next_frame(move |win, cx| {
                let Some(ws) = ws.upgrade() else { return };
                let Some(view) = view.upgrade() else { return };
                let active = ws
                    .read(cx)
                    .active_item(cx)
                    .and_then(|item| item.downcast::<Editor>())
                    .filter(|ed| source(ed, cx).is_some())
                    .or_else(|| view.read(cx).root_editor(cx));
                if let Some(ed) = active {
                    view.update(cx, |p, cx| p.watch(&ed, win, cx));
                }
            });
        }
        cx.observe_global::<Features>(|p, cx| {
            let prefs = *cx.global::<Features>();
            if p.preferences.always_follow != prefs.always_follow
                || (!prefs.always_follow && p.preferences.follow != prefs.follow)
            {
                let enabled = prefs.always_follow || prefs.follow;
                if p.follow != enabled {
                    p.toggle_with_sync(CursorSync::Reveal, cx);
                } else if prefs.always_follow {
                    p.sync_cursor(CursorSync::Reveal, cx);
                }
            }
            if p.mode == Mode::Live
                && (prefs.save_only != p.preferences.save_only
                    || prefs.partial != p.preferences.partial)
            {
                p.sleeping = true;
            }
            if !ui::vez_i18n::option("panel") && p.research.panel.as_ref().is_some_and(|v| !v.check)
            {
                p.research = Research::default();
            }
            p.preferences = prefs;
            if p.mode == Mode::Edit && !prefs.edit_pdf {
                // Keep the already loaded PDF, page and zoom. Revoke editing
                // in both docked and detached views without recompiling.
                p.mode = Mode::Pdf;
                p.stop_session(cx);
                if let Some(view) = &p.live {
                    view.update(cx, |v, cx| v.disable_pdf_edit(cx));
                    p.pdf_note = Some("PDF · Ctrl+F".into());
                }
                cx.emit(());
            }
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&workspace, window, |this, ws, event: &workspace::Event, window, cx| {
            if matches!(event, workspace::Event::ActiveItemChanged)
                // Avoid act_as here: when this preview itself becomes active,
                // that fallback would re-borrow it inside its own event handler.
                && let Some(editor) = ws.read(cx).active_item(cx).and_then(|item| item.downcast::<Editor>())
                && editor.entity_id() != this.editor.entity_id()
                && source(&editor, cx).is_some()
            {
                this.watch(&editor, window, cx);
                if this.browsing && this.mode==Mode::Live && let Some(buffer)=source(&editor,cx) {
                    this.set_document(buffer,window,cx);
                    return;
                }
                this.update_issue(None, cx);
                this.schedule_sync(cx);
            }
        })
        .detach();
        cx.subscribe_in(
            &project,
            window,
            |this, _, event: &project::Event, window, cx| match event {
                project::Event::DiagnosticsUpdated {
                    language_server_id,
                    paths,
                } if this.mode == Mode::Live
                    && this
                        .session
                        .as_ref()
                        .is_some_and(|s| s.server.server_id() == *language_server_id) =>
                {
                    this.update_issue(Some(paths), cx);
                }
                project::Event::LanguageServerRemoved(id)
                    if this
                        .session
                        .as_ref()
                        .is_some_and(|s| s.server.server_id() == *id) =>
                {
                    this.mapping_reply = None;
                    this.session = None;
                    this.restart(window, cx);
                }
                project::Event::LanguageServerAdded(_, name, _)
                    if this.mode == Mode::Live
                        && this.failed
                        && name == &LanguageServerName::new_static("tinymist") =>
                {
                    this.restart(window, cx);
                }
                project::Event::LanguageServerShowDocument(request) if request.take_focus => {
                    if this.mode == Mode::Edit
                        && !request.external
                        && let Some(tx) = &this.mapping_reply
                        && let Some(range) = request.selection
                        && let Ok(uri) = url::Url::parse(request.uri.as_str())
                        && let Ok(file) = uri.to_file_path()
                        && file
                            .extension()
                            .is_some_and(|s| s.eq_ignore_ascii_case("typ"))
                    {
                        let pos = range.start;
                        let _ = tx.try_send(pdf_source::SourcePoint {
                            file,
                            row: pos.line,
                            col: pos.character,
                        });
                    }
                    if request.selection.is_some()
                        && request.uri.as_str().ends_with(".typ")
                        && this
                            .live
                            .as_ref()
                            .is_some_and(|v| v.update(cx, |v, _| v.take_click()))
                    {
                        this.sync_task = None;
                        this.reverse_jump = Some(Instant::now());
                        if this.floating.is_some() {
                            window.activate_window();
                        }
                        if let Some(editor) = this.editor.upgrade() {
                            window.focus(&editor.focus_handle(cx), cx);
                        }
                        log::debug!("Live reverse jump {:?}", request.selection);
                    }
                }
                _ => {}
            },
        )
        .detach();
        cx.on_release(|this, cx| {
            this.notify_status(cx);
            this.stop(cx);
            this.resume(cx);
            if let Some(handle) = this.floating.take() {
                cx.defer(move |cx| {
                    handle.update(cx, |_, win, _| win.remove_window()).ok();
                });
            }
        })
        .detach();
        // Restored tabs behind another item should not compile until visible.
        if !reopening {
            this.restart(window, cx);
        }
        this
    }

    fn set_document(&mut self, root: Entity<Buffer>, window: &mut Window, cx: &mut Context<Self>) {
        if self.root != root || self.failed {
            if self.root != root {
                self.research = Research::default();
                self.resume(cx);
                self.root_registration = None;
                self.clear_live(cx);
                self.export_when_ready = false;
                cx.emit(());
                self.mode = Mode::Live;
                self.pdf_job = None;
                self.pdf_note = None;
                self.page = 1;
                self.clear_page(cx);
            }
            self.bookmark = None;
            self.root = root;
            self.restart(window, cx);
        } else {
            self.schedule_sync(cx);
        }
    }
    fn watch(&mut self, editor: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        self.saves = Some(
            cx.subscribe_in(editor, window, |p, _, ev: &EditorEvent, win, cx| {
                if matches!(ev, EditorEvent::DirtyChanged | EditorEvent::Saved)
                    && p.mode == Mode::Live
                    && p.preferences.save_only
                {
                    p.sync_saved_view(cx);
                }
                if matches!(ev, EditorEvent::Saved) && p.mode != Mode::Live {
                    p.compile_pdf(win, true, cx);
                }
            }),
        );
        log::debug!("Typst preview tracking editor {:?}", editor.entity_id());
        self.editor = editor.downgrade();
        let mut selecting = None;
        self.selection = Some(cx.subscribe(
            editor,
            move |this, editor, event: &EditorEvent, cx| {
                if let EditorEvent::SelectionsChanged { local } = event {
                    let selections = &editor.read(cx).selections;
                    let newest = selections.newest_anchor();
                    let key = (newest.id, newest.head());
                    let pending = *local && selections.pending_anchor().is_some();
                    if let Some(sync) = CursorSync::selection(&mut selecting, key, pending) {
                        this.sync_cursor(sync, cx);
                    }
                }
            },
        ));
    }

    fn sync_saved_view(&self, cx: &mut Context<Self>) {
        if !self.preferences.save_only {
            return;
        }
        if let Some(live) = &self.live {
            let saved_root = self.saved_source(cx);
            live.update(cx, |v, _| v.use_saved_source(saved_root));
        }
        self.notify_status(cx);
    }
    fn saved_source(&self, cx: &mut App) -> Option<(PathBuf, Value)> {
        if !self.preferences.save_only {
            return None;
        }
        let path = path_of(&self.root, cx)?;
        let base = workspace_root(&self.project, &path, cx).ok()?;
        let dirty = self
            .project
            .read(cx)
            .opened_buffers(cx)
            .into_iter()
            .any(|b| {
                b.read(cx).is_dirty() && path_of(&b, cx).is_some_and(|p| p.starts_with(&base))
            });
        dirty.then(|| (base, compiler_options(&self.project, &path, cx)))
    }
    fn position(&self, cx: &App) -> Option<live_pages::Bookmark> {
        self.live
            .as_ref()
            .map(|v| v.read(cx).position())
            .or(self.bookmark)
    }
    fn schedule_sync(&mut self, cx: &mut Context<Self>) {
        self.sync_cursor(CursorSync::Follow, cx);
    }
    fn sync_cursor(&mut self, sync: CursorSync, cx: &mut Context<Self>) {
        // While stopped, edits must neither schedule a jump nor cancel an
        // explicit one-shot reveal still waiting for a page.
        let click_only = self.preferences.click_only && !self.preferences.always_follow;
        if !sync.allowed(self.follow, click_only) {
            return;
        }
        let automatic = sync == CursorSync::Follow;
        let Some(view) = &self.live else { return };
        let live = view.read(cx);
        if self.mode != Mode::Live
            || !live.visible()
            || automatic
                && self
                    .reverse_jump
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(150))
        {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        // Consecutive misses on a secondary document still get a final
        // lookup when the cursor stops. Returning to the paper is immediate.
        let quiet = automatic
            && live
                .unanswered_source()
                .is_some_and(|path| {
                    self.editor
                        .upgrade()
                        .and_then(|e| source(&e, cx))
                        .and_then(|b| path_of(&b, cx))
                        .as_ref()
                        == Some(path)
                });
        // Resolve an already mapped glyph without waiting for the LSP debounce.
        // A miss moves no state forward. Re-read the editor after the delay.
        let local = automatic && !quiet && live.has_anchor();
        let target = (view.entity_id(), live.navigation_id);
        self.sync_task = Some(cx.spawn(async move |this, cx| {
            for local_only in [true, false] {
                if local_only {
                    if !local {
                        continue;
                    }
                } else if automatic {
                    cx.background_executor()
                        .timer(Duration::from_millis(if quiet { 180 } else { 45 }))
                        .await;
                }
                let Some((path, pos)) = this
                    .update(cx, |this, cx| {
                        let view = this.live.as_ref()?;
                        if (view.entity_id(), view.read(cx).navigation_id) != target {
                            return None;
                        }
                        let editor = this.editor.upgrade()?;
                        let buffer = source(&editor, cx)?;
                        // Chapters may live outside the root directory. Only rule
                        // out an editor known to belong to a different server.
                        if buffer != this.root
                            && let Some(id) = this.project.read(cx).language_server_id_for_name(
                                buffer.read(cx),
                                &LanguageServerName::new_static("tinymist"),
                                cx,
                            )
                            && id != session.server.server_id()
                        {
                            return None;
                        }
                        let path = path_of(&buffer, cx)?;
                        let (pos, hint) = editor.update(cx, |editor, cx| {
                            let snapshot = editor.display_snapshot(cx);
                            let mut point = editor.selections.newest(&snapshot).head();
                            let buffer = snapshot.buffer_snapshot();
                            // There is no source span at EOF. Use the preceding
                            // visible character and preserve UTF-16 boundaries.
                            if point == buffer.text_summary().lines_utf16() {
                                let mut offset = buffer.len();
                                for ch in buffer.reversed_chars_at(offset).take(128) {
                                    offset = offset - ch.len_utf8();
                                    if !ch.is_whitespace() {
                                        point = buffer.offset_to_point_utf16(offset);
                                        break;
                                    }
                                }
                            }
                            let mut start = point;
                            start.column = 0;
                            let offset = buffer.point_utf16_to_offset(point);
                            let column =
                                live_pages::preview_column(buffer.text_for_range(start..point));
                            let left = buffer.reversed_chars_at(offset);
                            let right = buffer.chars_at(offset);
                            let (character, hint) = if automatic {
                                (column, live_pages::delta::Hint::new(left, right))
                            } else {
                                live_pages::delta::Hint::clicked(column, left, right)
                            };
                            let pos = lsp::Position {
                                line: point.row,
                                character,
                            };
                            (pos, hint)
                        });
                        view.update(cx, |v, cx| {
                            v.request_cursor(&path, pos, hint, local_only, sync, cx)
                        })
                        .then_some((path, pos))
                    })
                    .ok()
                    .flatten()
                else {
                    return;
                };
                if !local_only {
                    session.scroll(&path, pos).await;
                }
            }
        }));
    }

    fn stop(&mut self, cx: &mut App) {
        self.clear_live(cx);
        self.stop_session(cx);
    }

    fn stop_session(&mut self, cx: &mut App) {
        self.mapping_reply = None;
        self.sync_task = None;
        // The detached window can also own the previous renderer.
        self.clear_page(cx);
        if let Some(session) = self.session.take() {
            session.stop(cx);
        }
    }

    fn lookup(&self, cx: &App) -> Option<(Arc<LanguageServer>, PathBuf)> {
        let path = path_of(&self.root, cx)?;
        let project = self.project.read(cx);
        let id = project.language_server_id_for_name(
            self.root.read(cx),
            &LanguageServerName::new_static("tinymist"),
            cx,
        )?;
        let server = project.lsp_store().read(cx).language_server_for_id(id)?;
        Some((server, path))
    }

    fn restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.root_registration.is_none() {
            self.root_registration = Some(self.project.update(cx, |p, cx| {
                p.register_buffer_with_language_servers(&self.root, cx)
            }));
        }
        self.sleeping = false;
        self.idle_task = None;
        if self.mode != Mode::Live {
            self.compile_pdf(window, true, cx);
            return;
        }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.bookmark = self.position(cx);
        let restoring = self.bookmark.is_some();
        if self
            .live
            .as_ref()
            .is_some_and(|view| view.update(cx, |v, cx| v.suspend_for_restart(cx)))
        {
            self.stop_session(cx);
        } else {
            self.stop(cx);
        }
        self.failed = false;
        self.status = "Starting Tinymist…".into();
        let prefs = self.preferences;
        let slide = self.slides;
        self.compilation = CompileInfo::default();
        self.notify_status(cx);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        self.generation = serial;
        let owner = Window::window_handle(window);
        cx.notify();
        // Keep this request alive even if the tab closes, so any late successful
        // response can still be paired with doKillPreview.
        cx.spawn(async move |this, cx| {
            let mut attempts = 0;
            let (server, path) = loop {
                let Ok(Some(result)) = this.update(cx, |this, cx| (this.generation == serial).then(|| this.lookup(cx))) else { return };
                if let Some(found) = result {
                    break found;
                }
                attempts += 1;
                if attempts >= 80 {
                    this.update(cx, |this, cx| this.fail(serial, "Tinymist unavailable. Check the Typst extension and project trust, then retry.".into(), cx)).ok();
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(250)).await;
            };
            let session = Session {
                server,
                id: format!("zed-{}-{serial}", std::process::id()),
            };
            let (ready, painted) = smol::channel::bounded(1);
            if this.update(cx,|_,cx|watch_compiler(&session.server,&path,cx)).is_err(){return;}
            let result = session.start(path.clone(),prefs.save_only,prefs.partial,slide).await;
            let installed = this
                .update(cx, |this, cx| {
                    if serial != this.generation {
                        return false;
                    }
                    match result {
                        Ok(port) => {
                            this.session=Some(session.clone());
                            this.mapping_port=port;
                            let origin=(cx.weak_entity(),owner);
                            let saved_root=this.saved_source(cx);
                            let view = cx.new(|cx| {
                                let mut view = Live::new(
                                    Some(session.clone()), path, port, Some(ready),
                                    this.follow, Some(origin), None, cx,
                                );
                                view.use_saved_source(saved_root);
                                if let Some(old) = &this.live {
                                    old.update(cx, |old, _| view.take_display(old));
                                }
                                if let Some(pos) = this.bookmark.take() {
                                    view.restore(pos);
                                }
                                // Activation can change while doStartPreview is pending.
                                if this.idle_task.is_some() && this.floating.is_none() {
                                    view.hide();
                                }
                                view
                            });
                            this.mount_live(view, cx);
                            this.update_issue(None, cx);
                            this.resume_research(cx);
                            if std::mem::take(&mut this.export_when_ready){
                                this.save_live(owner,cx);
                            }
                            true
                        }
                        Err(error) => {
                            this.fail(serial, format!("Preview error: {error}").into(), cx);
                            false
                        }
                    }
                })
                .unwrap_or(false);
            if !installed {
                cx.update(|cx| session.stop(cx));
                return;
            }
            // The first successful paint triggers the initial source lookup.
            // Dropping the view closes the channel, including during restarts.
            if painted.recv().await.is_err() {
                return;
            }
            this.update(cx, |this, cx| {
                if this.generation == serial && !restoring {
                    this.schedule_sync(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn fail(&mut self, serial: u64, message: SharedString, cx: &mut Context<Self>) {
        if serial == self.generation {
            self.failed = true;
            self.notify_status(cx);
            self.export_when_ready = false;
            self.status = message;
            if let Some(view) = &self.live {
                view.update(cx, |v, cx| v.error(self.status.clone(), cx));
            }
            self.resume_research(cx);
            cx.notify();
        }
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.preferences.always_follow {
            self.sync_cursor(CursorSync::Reveal, cx);
        } else {
            self.toggle_with_sync(CursorSync::Reveal, cx);
        }
    }
    fn toggle_with_sync(&mut self, sync: CursorSync, cx: &mut Context<Self>) {
        self.follow = !self.follow;
        self.sync_task = None;
        cx.emit(());
        if let Some(view) = &self.live {
            view.update(cx, |v, cx| {
                v.follow(self.follow);
                cx.notify();
            });
        }
        if self.follow {
            self.sync_cursor(sync, cx);
        }
        cx.notify();
    }

    fn clear_live(&mut self, cx: &mut App) {
        if self.live.take().is_some()
            && let Some(handle) = self.floating
        {
            handle
                .update(cx, |f, _, cx| {
                    f.live = None;
                    cx.notify();
                })
                .ok();
        }
    }
    fn zoom(&self, direction: i32, cx: &mut Context<Self>) {
        if let Some(view) = &self.live {
            view.update(cx, |v, cx| v.zoom(1.2f32.powi(direction), None, cx));
            return;
        }
    }
}

impl EventEmitter<()> for Preview {}
impl Focusable for Preview {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Item for Preview {
    type Event = ();
    fn tab_content_text(&self, _: usize, cx: &App) -> SharedString {
        let path = path_of(&self.root, cx);
        let name = path
            .as_deref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("Typst");
        format!("Preview · {name}").into()
    }

    fn deactivated(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.floating.is_some() {
            return;
        }
        log::debug!("Typst preview deactivated");
        if let Some(view) = &self.live {
            view.update(cx, |v, _| v.hide());
        }
        self.sync_task = None;
        // A hidden manual view can rest too. Record its place before
        // dropping page images and closing the preview socket.
        if self.mode == Mode::Live && !self.sleeping {
            self.idle_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(120))
                    .await;
                this.update(cx, |p, cx| {
                    if p.mode == Mode::Live
                        && p.floating.is_none()
                        && let Some(view) = &p.live
                        && !view.read(cx).visible()
                    {
                        p.bookmark = Some(view.read(cx).position());
                        p.generation = 0;
                        p.sleeping = true;
                        p.stop(cx);
                        p.root_registration = None;
                        log::debug!("Released hidden Typst preview");
                    }
                })
                .ok();
            }));
        }
    }
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.idle_task = None;
        if self.sleeping {
            self.restart(window, cx);
        }
        let mut body = v_flex()
            .size_full()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|p, event: &gpui::KeyDownEvent, _, cx| {
                let key = &event.keystroke;
                if matches!(key.key.as_str(), "f" | "g")
                    && key.modifiers.control
                    && !key.modifiers.shift
                    && !key.modifiers.alt
                    && p.floating.is_none()
                    && let Some(live) = &p.live
                {
                    live.update(cx, |v, cx| {
                        if key.key == "f" {
                            v.find(cx)
                        } else {
                            v.enter_page(cx)
                        }
                    });
                    cx.stop_propagation();
                }
            }))
            .child(self.tools(cx));
        if let Some(note) = &self.pdf_note {
            body = body.child(div().px_2().text_sm().child(note.clone()));
        }
        if let Some(panel) = self.research_panel(cx) {
            body = body.child(panel);
        }
        if self.floating.is_some() {
            return body.child(div().p_3().child("Preview in separate window"));
        }
        if let Some(live) = &self.live {
            return body.child(live.clone());
        }
        if let Some(page) = &self.raster {
            return body.child(page.clone());
        }
        body.child(div().p_3().child(self.status.clone()))
    }
}

include!("typst_tools.rs");
include!("tinymist_tools.rs");
include!("pdf_edit.rs");
include!("preview_session.rs");
include!("preview_actions.rs");
include!("reference_view.rs");
