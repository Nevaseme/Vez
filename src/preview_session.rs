// SPDX-License-Identifier: GPL-3.0-or-later
// The workspace owns the split and the tab. We store only its entry point and
// reading position, never document content, rendered pages or edit fields.
use super::*;
use workspace::{ItemId, SerializableItem, WorkspaceId};

pub(super) mod preview_db {
    use db::{
        query,
        sqlez::{domain::Domain, thread_safe_connection::ThreadSafeConnection},
        sqlez_macros::sql,
    };
    use std::path::PathBuf;
    use workspace::{ItemId, WorkspaceDb, WorkspaceId};
    pub struct PreviewDb(ThreadSafeConnection);
    impl Domain for PreviewDb {
        const NAME: &str = "TypstPreviewDb";
        const MIGRATIONS: &[&str] = &[
            sql!(
                CREATE TABLE typst_previews (
                    workspace_id INTEGER,
                    item_id INTEGER,
                    abs_path BLOB NOT NULL,
                    state TEXT NOT NULL,
                    PRIMARY KEY(workspace_id,item_id),
                    FOREIGN KEY(workspace_id) REFERENCES workspaces(workspace_id) ON DELETE CASCADE
                ) STRICT;
            ),
            sql!(
                CREATE TABLE typst_document_choices (
                    workspace_id INTEGER NOT NULL,
                    chapter BLOB NOT NULL,
                    document BLOB NOT NULL,
                    PRIMARY KEY(workspace_id,chapter),
                    FOREIGN KEY(workspace_id) REFERENCES workspaces(workspace_id) ON DELETE CASCADE
                ) STRICT;
            ),
        ];
    }
    db::static_connection!(PreviewDb, [WorkspaceDb]);
    impl PreviewDb {
        query! {
            pub async fn remember_document(workspace:WorkspaceId,chapter:PathBuf,document:PathBuf)->Result<()> {
                INSERT OR REPLACE INTO typst_document_choices(workspace_id,chapter,document) VALUES (?,?,?)
            }
        }
        query! {
            pub fn preferred_document(workspace:WorkspaceId,chapter:PathBuf)->Result<Option<PathBuf>> {
                SELECT document FROM typst_document_choices WHERE workspace_id=? AND chapter=?
            }
        }
        query! {
            pub async fn save_preview(item:ItemId, workspace:WorkspaceId,path:PathBuf,state:String)->Result<()> {
                INSERT OR REPLACE INTO typst_previews(item_id,workspace_id,abs_path,state) VALUES (?,?,?,?)
            }
        }
        query! {
            pub fn get_preview(item:ItemId, workspace:WorkspaceId)->Result<Option<(PathBuf,String)>> {
                SELECT abs_path,state FROM typst_previews WHERE item_id=? AND workspace_id=?
            }
        }
    }
}

fn load_root(
    project: &Entity<Project>,
    path: &std::path::Path,
    cx: &mut App,
) -> Result<Task<Result<Entity<Buffer>>>> {
    workspace_root(project, path, cx)?;
    ensure!(
        path.extension()
            .is_some_and(|p| p.eq_ignore_ascii_case("typ")),
        "Expected a Typst file"
    );
    let key = project
        .read(cx)
        .project_path_for_absolute_path(path, cx)
        .context("File is outside the open project")?;
    Ok(project.update(cx, |p, cx| p.open_buffer(key, cx)))
}

impl SerializableItem for Preview {
    fn serialized_item_kind() -> &'static str {
        "TypstPreview"
    }
    fn cleanup(
        id: WorkspaceId,
        items: Vec<ItemId>,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<()>> {
        let db = preview_db::PreviewDb::global(cx);
        workspace::delete_unloaded_items(items, id, "typst_previews", &db, cx)
    }
    fn deserialize(
        project: Entity<Project>,
        ws: WeakEntity<Workspace>,
        id: WorkspaceId,
        item: ItemId,
        win: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Entity<Self>>> {
        let db = preview_db::PreviewDb::global(cx);
        win.spawn(cx, async move |cx| {
            let (path, data) = db.get_preview(item, id)?.context("Missing preview state")?;
            let (mode, follow, pos): (String, bool, Option<(usize, f32, f32, f32)>) =
                serde_json::from_str(&data)?;
            let bookmark = pos.and_then(live_pages::Bookmark::decode);
            let base = cx.update(|_, cx| workspace_root(&project, &path, cx))??;
            let file = path.clone();
            ensure!(
                cx.background_spawn(
                    async move { preview_root::plain(&base, &file) && file.is_file() }
                )
                .await,
                "Preview source unavailable"
            );
            let root = cx.update(|_, cx| load_root(&project, &path, cx))??.await?;
            cx.update(|win, cx| {
                let ws = ws.upgrade().context("Workspace closed")?;
                // Other items may still be deserializing. The active editor
                // subscription attaches to the actual pane after restoration.
                let existing = ws
                    .read(cx)
                    .items_of_type::<Editor>(cx)
                    .find(|e| source(e, cx).as_ref() == Some(&root));
                let ed = existing.unwrap_or_else(|| {
                    cx.new(|cx| Editor::for_buffer(root.clone(), Some(project.clone()), win, cx))
                });
                let view = cx.new(|cx| {
                    Preview::new(
                        ws,
                        project,
                        root,
                        ed,
                        win,
                        cx,
                        Some((mode, follow, bookmark)),
                    )
                });
                Ok(view)
            })?
        })
    }
    fn serialize(
        &mut self,
        ws: &mut Workspace,
        item: ItemId,
        _closing: bool,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<()>>> {
        let id = ws.database_id()?;
        let path = path_of(&self.root, cx)?;
        let db = preview_db::PreviewDb::global(cx);
        let pos = self.position(cx).map(|p| p.encode());
        let mode = match self.mode {
            Mode::Pdf => "pdf",
            Mode::Draft => "draft",
            Mode::Edit => "edit",
            _ => "live",
        };
        let state = json!([mode, self.follow, pos]).to_string();
        Some(cx.background_spawn(async move { db.save_preview(item, id, path, state).await }))
    }
    fn should_serialize(&self, _: &()) -> bool {
        true
    }
}

// Both preview and export use the project's unsaved buffers. A rope clone
// shares the text, and only files visited by the worker become strings.
pub(super) fn discover_documents(
    project: &Entity<Project>,
    base: &std::path::Path,
    file: &std::path::Path,
    cx: &mut App,
) -> Option<Task<Vec<PathBuf>>> {
    let mut edits = std::collections::BTreeMap::new();
    let mut budget = preview_root::MAX_BYTES;
    for buffer in project.read(cx).opened_buffers(cx) {
        let b = buffer.read(cx);
        if b.is_dirty()
            && let Some(path) = path_of(&buffer, cx)
            && preview_root::in_scope(base, file, &path)
            && !edits.contains_key(&path)
        {
            budget = budget.checked_sub(b.len())?;
            edits.insert(path, b.as_rope().clone());
        }
    }
    let (dir, current) = (base.to_owned(), file.to_owned());
    Some(cx.background_spawn(async move {
        preview_root::discover(&dir, &current, edits).unwrap_or_default()
    }))
}

type AfterOpen = fn(&mut Preview, &mut Window, &mut Context<Preview>);
pub(super) fn discover_root(
    ws: &mut Workspace,
    editor: Entity<Editor>,
    file: Entity<Buffer>,
    win: &mut Window,
    cx: &mut Context<Workspace>,
    after: Option<AfterOpen>,
    choose: bool,
) -> bool {
    if !choose && !ui::vez_i18n::option("auto-root") {
        return false;
    }
    let Some(path) = path_of(&file, cx) else {
        return false;
    };
    let project = ws.project().clone();
    let Ok(base) = workspace_root(&project, &path, cx) else {
        return false;
    };
    if project
        .read(cx)
        .find_worktree(&path, cx)
        .is_none_or(|(tree, _)| tree.read(cx).is_single_file())
    {
        return false;
    }
    let workspace_id = ws.database_id();
    let db = preview_db::PreviewDb::global(cx);
    let Some(scan) = discover_documents(&project, &base, &path, cx) else {
        return false;
    };
    cx.spawn_in(win, async move |ws, cx| {
        let candidates = scan.await;
        let active = |w: &Workspace, cx: &App| {
            w.active_item(cx)
                .is_some_and(|i| i.item_id() == editor.entity_id())
                && source(&editor, cx).as_ref() == Some(&file)
                && path_of(&file, cx).as_ref() == Some(&path)
        };
        if !ws.update(cx, |w, cx| active(w, cx))? {
            return Ok(());
        }
        // A stored path is only a preference, never permission to load a file.
        let preferred = workspace_id.filter(|_| !choose && !candidates.is_empty())
            .and_then(|id|db.preferred_document(id,path.clone()).log_err().flatten());
        let remembered = preferred.as_ref().filter(|p| **p==path || candidates.contains(p));
        let mut selected=false;
        let choice = match candidates.len() {
            _ if remembered.is_some() => remembered.filter(|p| **p != path),
            0 => None,
            1 if !choose => candidates.first(),
            _ => {
                let mut first = 0;
                loop {
                    let choices = &candidates[first..(first + 3).min(candidates.len())];
                    let names: Vec<_> = choices
                        .iter()
                        .map(|p| p.strip_prefix(&base).unwrap_or(p).to_string_lossy())
                        .collect();
                    let mut buttons: Vec<&str> = names.iter().map(|s| s.as_ref()).collect();
                    if candidates.len() > 3 {
                        buttons.push("More documents…");
                    }
                    buttons.extend(["Current file only", "Cancel"]);
                    let prompt = cx.update(|win, cx| {
                        win.prompt(
                            gpui::PromptLevel::Info,
                            "Preview document",
                            Some("Remember this choice for the current file. Change it in the preview menu."),
                            &buttons,
                            cx,
                        )
                    })?;
                    let Ok(index) = prompt.await else {
                        return Ok(());
                    };
                    selected=true;
                    if let Some(path) = choices.get(index) {
                        break Some(path);
                    }
                    if index == buttons.len() - 2 {
                        break None;
                    }
                    if index == choices.len() && candidates.len() > 3 {
                        first += choices.len();
                        if first == candidates.len() {
                            first = 0
                        }
                        continue;
                    }
                    return Ok(());
                }
            }
        };
        let root = if let Some(parent) = choice {
            let loaded = async { cx.update(|_, cx| load_root(&project, parent, cx))??.await }.await;
            match loaded {
                Ok(root) => root,
                Err(err) => {
                    ws.update(cx, |w, cx| w.show_error(err, cx))?;
                    return Ok(());
                }
            }
        } else {
            file.clone()
        };
        ws.update_in(cx, |w, win, cx| {
            if active(w, cx) {
                if selected && let Some(id)=workspace_id {
                    let document=choice.unwrap_or(&path).to_owned();
                    let chapter=path.clone();
                    cx.background_spawn(async move {db.remember_document(id,chapter,document).await.log_err();}).detach();
                }
                open_document(w, editor.clone(), root, win, cx);
                let view = w.items_of_type::<Preview>(cx).next();
                if let (Some(v), Some(f)) = (view, after) {
                    v.update(cx, |v, cx| f(v, win, cx));
                }
            }
        })?;
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
    true
}
