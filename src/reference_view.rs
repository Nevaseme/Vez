// SPDX-License-Identifier: GPL-3.0-or-later
// Reference tools run only after Zed has resolved a hover, or on explicit
// request. They never change the preview's cursor, scroll history or root.
use manuscript::{Index, Kind, Place};
use std::collections::BTreeMap as Map;

type Spots = Map<String, (usize, f32)>;
struct Catalog {
    stamp: (u64, u64),
    at: Instant,
    index: Index,
    page: Spots,
    layout: bool,
    diagnostics: Vec<(Place, String)>,
}
#[derive(Default)]
struct Research {
    catalog: Option<Arc<Catalog>>,
    panel: Option<Panel>,
    job: Option<Task<()>>,
}
#[derive(Default)]
struct Panel {
    check: bool,
    waiting: bool,
    kind: Option<Kind>,
    uses: Option<String>,
    message: Option<String>,
    blank: Vec<(usize, String)>,
    offset: usize,
    query: String,
}

// A new in-memory didOpen can be absent from Tinymist's cached snapshot
// after an SVG export. Use a unique, short-lived sibling so that the same
// compiler can resolve the paper, including its unsaved chapters. Only the
// filename and query go here. Never overwrite an existing file.
fn query_file(path: &std::path::Path, text: &str) -> std::io::Result<std::fs::File> {
    use std::io::Write as _;
    use std::os::windows::fs::OpenOptionsExt as _;
    const DELETE_ON_CLOSE: u32 = 0x0400_0000;
    const HIDDEN_TEMPORARY: u32 = 0x102;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .attributes(HIDDEN_TEMPORARY)
        .custom_flags(DELETE_ON_CLOSE)
        .open(path)?;
    file.write_all(text.as_bytes())?;
    Ok(file)
}
async fn reference_positions(server: Arc<LanguageServer>, root: &std::path::Path) -> Result<Spots> {
    use base64::Engine as _;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let key = format!("zt-locations-{nonce:x}-{id:x}");
    let path = root.with_file_name(format!(".{key}.tmp"));
    let name = root
        .file_name()
        .and_then(|s| s.to_str())
        .context("Invalid Typst filename")?;
    let text = format!(
        r#"#include "./{}"
#context [#metadata(query(selector(figure).or(heading, math.equation.where(block:true))).map(it => {{
  let pos = it.location().position()
  (repr(it.at("label", default:none)), pos.page, pos.x.pt(), pos.y.pt())
}})) <{}>]"#,
        name.replace('\\', "\\\\").replace('"', "\\\""),
        key
    );
    let scratch = query_file(&path, &text)?;
    let data = command(
        &server,
        "tinymist.exportQuery",
        vec![
            json!(path),
            json!({"selector":format!("<{key}>"),"format":"json","field":"value"}),
            json!({"write":false}),
        ],
    )
    .await?
    .context("No layout information")?;
    drop(scratch);
    let bytes = data["data"].as_str().context("No metadata")?;
    ensure!(bytes.len() < 2 * 1024 * 1024, "Too many positions");
    let rows: Vec<Vec<(String, usize, f32, f32)>> =
        serde_json::from_slice(&base64::engine::general_purpose::STANDARD.decode(bytes)?)?;
    let mut spots = Map::new();
    for (label, page, _, y) in rows.into_iter().flatten() {
        if let Some(key) = label.strip_prefix('<').and_then(|s| s.strip_suffix('>'))
            && page > 0
            && page <= live_pages::MAX_PAGES
            && y.is_finite()
            && y >= 0.
        {
            spots.entry(key.to_owned()).or_insert((page, y));
        }
    }
    Ok(spots)
}
impl Preview {
    fn research_stamp(&self, cx: &App) -> (u64, u64) {
        (
            self.generation,
            self.live
                .as_ref()
                .map_or(0, |l| l.read(cx).revision().max(1)),
        )
    }
    fn catalog_job(
        &self,
        refresh: bool,
        layout: bool,
        cx: &mut Context<Self>,
    ) -> Result<Task<Result<Arc<Catalog>>>> {
        use language::ToPoint as _;
        let stamp = self.research_stamp(cx);
        if !refresh
            && let Some(cache) = &self.research.catalog
            && cache.stamp == stamp
            && (!layout || cache.layout)
            && cache.at.elapsed() < Duration::from_secs(12)
        {
            return Ok(Task::ready(Ok(cache.clone())));
        }
        let root = path_of(&self.root, cx).context("Open a local Typst document")?;
        let base = workspace_root(&self.project, &root, cx)?;
        let server = self
            .session
            .as_ref()
            .filter(|_| self.mode == Mode::Live)
            .map(|s| s.server.clone());
        let mut edits = Map::new();
        let mut diagnostics = vec![];
        for b in self.project.read(cx).opened_buffers(cx) {
            let Some(path) = path_of(&b, cx).filter(|s| s.starts_with(&base)) else {
                continue;
            };
            let buf = b.read(cx);
            if buf.is_dirty() {
                edits.insert(path.clone(), buf.as_rope().clone());
            }
            if let Some(server) = &server
                && refresh
            {
                let path = Arc::new(path);
                for e in buf
                    .buffer_diagnostics(Some(server.server_id()))
                    .into_iter()
                    .filter(|e| e.diagnostic.severity == lsp::DiagnosticSeverity::ERROR)
                    .take(128)
                {
                    let row = e.range.start.to_point(buf).row;
                    diagnostics.push((
                        Place {
                            path: path.clone(),
                            row,
                        },
                        e.diagnostic.message.as_ref().chars().take(180).collect(),
                    ));
                }
            }
        }
        Ok(cx.background_spawn(async move {
            let mut index = Index::build(
                &base,
                root.clone(),
                |path, remaining| {
                    let Some(text) = edits.remove(path) else {
                        return Ok(None);
                    };
                    ensure!(
                        text.len() <= remaining,
                        "Document exceeds the 8 MiB reference index limit"
                    );
                    Ok(Some(text.to_string()))
                },
                refresh && !layout && ui::vez_i18n::option("units"),
            )?;
            drop(edits);
            index.issues.retain(|(_, note)| {
                let key = if note.starts_with("No reference") {
                    "unused"
                } else if note.starts_with("Check reference") {
                    "broken"
                } else if note.starts_with("Check spacing") {
                    "units"
                } else if note.starts_with("Duplicate label") {
                    return true;
                } else {
                    "todos"
                };
                ui::vez_i18n::option(key)
            });
            diagnostics.retain(|(at, _)| index.contains(&at.path));
            let page = if layout
                && let Some(server) = server
                && diagnostics.is_empty()
                && index.entries.iter().any(|e| e.label.is_some())
            {
                reference_positions(server, &root)
                    .await
                    .log_err()
                    .unwrap_or_default()
            } else {
                Map::new()
            };
            Ok(Arc::new(Catalog {
                stamp,
                index,
                page,
                layout,
                diagnostics,
                at: Instant::now(),
            }))
        }))
    }

    fn resume_research(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.research.panel
            && panel.waiting
        {
            self.research_open(panel.check, cx);
        }
    }

    fn research_open(&mut self, check: bool, cx: &mut Context<Self>) {
        if !check && !ui::vez_i18n::option("panel") {
            return;
        }
        let waiting = self.mode == Mode::Live && self.session.is_none() && !self.failed;
        self.research.job = None;
        let previous = self
            .research
            .panel
            .take()
            .filter(|p| p.check == check)
            .unwrap_or_default();
        self.research.panel = Some(Panel {
            query: previous.query,
            kind: previous.kind,
            check,
            waiting,
            ..Default::default()
        });
        cx.notify();
        if waiting {
            return;
        }
        let job = match self.catalog_job(true, !check, cx) {
            Ok(job) => job,
            Err(e) => {
                self.research.catalog = None;
                self.research.panel.as_mut().unwrap().message = Some(e.to_string());
                return;
            }
        };
        let layout = check && ui::vez_i18n::option("layout");
        let pdf = if layout && self.mode == Mode::Live {
            self.live
                .as_ref()
                .and_then(|live| live.update(cx, |v, cx| v.check_pages(cx)))
        } else {
            None
        };
        self.research.job = Some(cx.spawn(async move |owner, cx| {
            let result = job.await;
            let mut blank = Vec::new();
            let mut message = None;
            if layout && ui::vez_i18n::option("layout") {
                match pdf {
                    Some(task) => match task.await {
                        Ok(pages) => blank = pages,
                        Err(e) => {
                            message = Some(format!(
                                "PDF check failed · {}",
                                e.to_string().chars().take(160).collect::<String>()
                            ))
                        }
                    },
                    None => {
                        message =
                            Some("Open Live and run again to check compilation and layout.".into())
                    }
                }
            }
            owner
                .update(cx, |p, cx| {
                    p.research.job = None;
                    let stamp = p.research_stamp(cx);
                    let Some(panel) = &mut p.research.panel else {
                        return;
                    };
                    panel.blank = blank;
                    panel.message = message;
                    p.research.catalog = match result {
                        Ok(data) if data.stamp == stamp => Some(data),
                        Ok(_) => {
                            panel.message = Some("Document changed. Run again.".into());
                            None
                        }
                        Err(e) => {
                            panel.message = Some(e.to_string());
                            None
                        }
                    };
                    cx.notify()
                })
                .ok();
        }));
    }
    fn insert_reference(&mut self, key: &str, win: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = &self.research.catalog else {
            return;
        };
        let Some(ed) = self.editor.upgrade() else {
            return;
        };
        if data.stamp != self.research_stamp(cx)
            || !source(&ed, cx)
                .and_then(|b| path_of(&b, cx))
                .is_some_and(|f| data.index.contains(&f))
            || ed.read(cx).selections.count() != 1
        {
            if let Some(panel) = &mut self.research.panel {
                panel.message = Some("Select a location in this paper and refresh the list.".into())
            }
            cx.notify();
            return;
        }
        let text = format!("@{key}");
        ed.update(cx, |e, cx| e.insert(&text, win, cx));
        win.focus(&ed.focus_handle(cx), cx);
    }

    fn research_panel(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        const COUNT: usize = 24;
        let panel = self.research.panel.as_ref()?;
        let check = panel.check;
        let mut top = h_flex()
            .w_full()
            .flex_wrap()
            .gap_1()
            .child(div().flex_1().child(if check {
                "Check document"
            } else {
                "References"
            }));
        if check && ui::vez_i18n::option("uncited") {
            top = top.child(
                Button::new("check-library", "Uncited works")
                    .on_click(cx.listener(|p, _, win, cx| p.tool("writing-uncited", win, cx))),
            );
        }
        top = top
            .child(
                Button::new("inspect-again", "Refresh")
                    .on_click(cx.listener(move |p, _, _, cx| p.research_open(check, cx))),
            )
            .child(
                Button::new("dismiss-inspector", "Close").on_click(cx.listener(|p, _, _, cx| {
                    p.research = Research::default();
                    cx.notify()
                })),
            );
        let mut panel_view = v_flex()
            .w_full()
            .px_2()
            .py_1()
            .gap_1()
            .border_b_1()
            .border_color(cx.theme().colors().border)
            .child(top);
        if panel.waiting || self.research.job.is_some() {
            return Some(panel_view.child("Checking…").into_any_element());
        }
        if let Some(message) = &panel.message {
            panel_view = panel_view.child(div().text_sm().child(message.clone()))
        }
        let Some(data) = &self.research.catalog else {
            return Some(panel_view.into_any_element());
        };
        if data.stamp != self.research_stamp(cx) {
            return Some(
                panel_view
                    .child("The document changed. Refresh to see current results.")
                    .into_any_element(),
            );
        }
        if data.index.incomplete {
            panel_view = panel_view.child("Some includes could not be indexed.")
        }
        let mut rows = v_flex()
            .id("typst-report-rows")
            .w_full()
            .max_h(rems(13.))
            .overflow_y_scroll();
        let mut n = 0usize;
        let start = panel.offset;
        let location = |at: &Place| {
            format!(
                "{} · {}",
                at.path.file_name().unwrap_or_default().to_string_lossy(),
                at.row + 1
            )
        };
        let jump = |i: usize, at: &Place, label: String| {
            let path = at.path.clone();
            let line = at.row;
            Button::new(("typst-location", i), label).on_click(
                cx.listener(move |p, _, w, c| p.go_source(path.as_ref().clone(), line, w, c)),
            )
        };
        if check {
            for (at, note) in data.diagnostics.iter().chain(&data.index.issues) {
                n += 1;
                if (start..start + COUNT).contains(&(n - 1)) {
                    rows = rows.child(jump(n, at, format!("{} · {}", location(at), note)));
                }
            }
            for &(page, ref problem) in &panel.blank {
                if !ui::vez_i18n::option("layout") {
                    break;
                }
                n += 1;
                if (start..start + COUNT).contains(&(n - 1)) {
                    rows = rows.child(
                        Button::new(("empty-page", page), format!("Page {page} · {problem}"))
                            .on_click(cx.listener(move |p, _, _, cx| {
                                if let Some(live) = &p.live {
                                    live.update(cx, |v, c| v.go_to_page(page, c))
                                }
                            })),
                    );
                }
            }
            if n == 0 && panel.message.is_none() && !data.index.incomplete {
                rows = rows.child("No issues found in the checked document.")
            }
        } else {
            use ui::vez_i18n::option;
            let mut tabs = h_flex().w_full().flex_wrap().gap_1();
            for (key, title, action) in [
                ("citations", "Citations…", "writing-cite"),
                ("symbols", "Symbols…", "writing-tm-symbol"),
            ] {
                if option(key) {
                    tabs = tabs.child(
                        Button::new(key, title)
                            .on_click(cx.listener(move |p, _, win, cx| p.tool(action, win, cx))),
                    );
                }
            }
            let search = if panel.query.is_empty() {
                "Find…".to_string()
            } else {
                format!("Find: {}", panel.query)
            };
            tabs = tabs.child(Button::new("find-entry", search).on_click(cx.listener(
                |p, _, _, cx| {
                    let query = p
                        .research
                        .panel
                        .as_ref()
                        .map(|a| a.query.clone())
                        .unwrap_or_default();
                    cx.spawn(async move |owner, cx| {
                        if let Ok(reply) = writing_request(
                            "find-entry",
                            json!({"text":query,"japanese":ui::vez_i18n::enabled()}),
                        )
                        .await
                            && let Some(value) = reply["query"].as_str()
                        {
                            owner
                                .update(cx, |p, cx| {
                                    if let Some(panel) = &mut p.research.panel {
                                        panel.offset = 0;
                                        panel.uses = None;
                                        panel.query = value.trim().to_lowercase();
                                        cx.notify()
                                    }
                                })
                                .ok();
                        }
                    })
                    .detach();
                },
            )));
            for (id, (label, kind)) in [
                ("All", None),
                ("Figures", Some(Kind::Figure)),
                ("Tables", Some(Kind::Table)),
                ("Equations", Some(Kind::Equation)),
                ("Headings", Some(Kind::Heading)),
            ]
            .into_iter()
            .enumerate()
            {
                if let Some(k) = kind
                    && !option(if k == Kind::Heading {
                        "headings"
                    } else {
                        "labels"
                    })
                {
                    continue;
                }
                tabs = tabs.child(
                    Button::new(("reference-kind", id), label)
                        .toggle_state(panel.kind == kind && panel.uses.is_none())
                        .on_click(cx.listener(move |p, _, _, cx| {
                            if let Some(panel) = &mut p.research.panel {
                                panel.uses = None;
                                panel.kind = kind;
                                panel.offset = 0;
                            }
                            cx.notify()
                        })),
                );
            }
            panel_view = panel_view.child(tabs);
            if let Some(label) = &panel.uses {
                panel_view = panel_view.child(format!("References to @{label}"));
                for at in data.index.uses.get(label).into_iter().flatten() {
                    n += 1;
                    if (start..start + COUNT).contains(&(n - 1)) {
                        rows = rows.child(jump(n, at, location(at)));
                    }
                }
                if n == 0 {
                    rows = rows.child("No references found.")
                }
            } else {
                for e in &data.index.entries {
                    if !option(if e.kind == Kind::Heading {
                        "headings"
                    } else {
                        "labels"
                    }) || (!panel.query.is_empty()
                        && !e.title.to_lowercase().contains(&panel.query)
                        && !e
                            .label
                            .as_deref()
                            .unwrap_or_default()
                            .to_lowercase()
                            .contains(&panel.query))
                        || panel.kind.is_some_and(|kind| kind != e.kind)
                    {
                        continue;
                    }
                    n += 1;
                    if !(start..start + COUNT).contains(&(n - 1)) {
                        continue;
                    }
                    let tag = e.label.as_deref().unwrap_or("");
                    let pos = data
                        .page
                        .get(tag)
                        .map(|(page, _)| format!("p. {page}"))
                        .map(|pos| format!("{} · {pos}", location(&e.at)))
                        .unwrap_or_else(|| location(&e.at));
                    let caption = if e.title.is_empty() { tag } else { &e.title };
                    let label = format!(
                        "{} · {} · {}",
                        e.kind.title(),
                        caption.chars().take(44).collect::<String>(),
                        pos
                    );
                    let mut row = h_flex()
                        .w_full()
                        .flex_wrap()
                        .gap_1()
                        .child(jump(n, &e.at, label));
                    if let Some(tag) = e.label.as_ref() {
                        let uses = data.index.uses.get(tag).map_or(0, Vec::len);
                        let a = tag.clone();
                        let b = tag.clone();
                        let c = tag.clone();
                        row = row
                            .child(
                                Button::new(("reference-uses", n), format!("{uses} uses"))
                                    .on_click(cx.listener(move |p, _, _, cx| {
                                        if let Some(panel) = &mut p.research.panel {
                                            panel.uses = Some(a.clone());
                                            panel.offset = 0;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(("reference-insert", n), format!("Insert @{tag}"))
                                    .on_click(cx.listener(move |p, _, win, cx| {
                                        p.insert_reference(&b, win, cx)
                                    })),
                            )
                            .on_mouse_down(
                                gpui::MouseButton::Right,
                                cx.listener(move |p, _, win, cx| {
                                    cx.stop_propagation();
                                    p.insert_reference(&c, win, cx)
                                }),
                            );
                    }
                    rows = rows.child(row)
                }
                if n == 0 {
                    rows = rows.child("No matching entries.")
                }
            }
        }
        if n > COUNT {
            let mut nav =
                h_flex()
                    .gap_2()
                    .child(format!("{}–{} / {}", start + 1, (start + COUNT).min(n), n));
            for (label, next) in [
                ("Previous", start.checked_sub(COUNT)),
                ("Next", (start + COUNT < n).then_some(start + COUNT)),
            ] {
                if let Some(next) = next {
                    nav = nav.child(Button::new(label, label).on_click(cx.listener(
                        move |p, _, _, cx| {
                            if let Some(panel) = &mut p.research.panel {
                                panel.offset = next;
                            }
                            cx.notify();
                        },
                    )))
                }
            }
            panel_view = panel_view.child(nav);
        }
        Some(panel_view.child(rows).into_any_element())
    }
}

// Intercept only a live preview click. Return the resolved range to Zed's
// existing handler so it still opens, focuses and selects exactly once.
fn redirect_generated(
    ws: &Workspace,
    request: &project::LanguageServerShowDocumentRequest,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Option<editor::hover_popover::PreviewJump> {
    if !request.uri.as_str().ends_with(".typ") {
        return None;
    }
    let view = ws.items_of_type::<Preview>(cx).next()?;
    let p = view.read(cx);
    if p.mode != Mode::Live {
        return None;
    }
    let live = p.live.clone()?;
    let (at, hit) = live.read(cx).click_context()?;
    let root = path_of(&p.root, cx)?;
    let project = p.project.clone();
    let original = (request.uri.clone(), request.selection?);
    let file = url::Url::parse(original.0.as_str())
        .ok()?
        .to_file_path()
        .ok()?;
    let base = workspace_root(&project, &root, cx).ok()?;
    if !file.starts_with(&base) {
        return None;
    }
    let pos = original.1.start;
    // Rope clones share their text. Materialize a string only for a file
    // actually visited by the resolver, on the background executor.
    let mut snapshots = Map::new();
    for b in project.read(cx).opened_buffers(cx) {
        let buf = b.read(cx);
        if let Some(path) = path_of(&b, cx).filter(|path| path.starts_with(&base)) {
            if buf.len() > 8 * 1024 * 1024 {
                if path == file || buf.is_dirty() {
                    return Some(Task::ready(None));
                }
                continue;
            }
            if path == file || buf.is_dirty() || path == root {
                snapshots.insert(path, buf.as_rope().clone());
            }
        }
    }
    let dir = base.clone();
    let check = cx.background_spawn(async move {
        manuscript::resolve_jump(&dir, &root, &file, pos.line, pos.character, &hit, |p| {
            snapshots.remove(p).map(|r| r.to_string())
        })
    });
    let active = ws.active_item(cx).map(|item| item.item_id());
    let live = live.downgrade();
    let view = view.downgrade();
    Some(cx.spawn_in(window, async move |ws, cx| {
        let valid = |workspace: &Workspace, cx: &App| {
            workspace.active_item(cx).map(|item| item.item_id()) == active
                && view.upgrade().is_some_and(|p| {
                    p.read(cx).live.as_ref().is_some_and(|v| {
                        v.entity_id() == live.entity_id() && v.read(cx).current_click(at)
                    })
                })
        };
        let result = check.await;
        if !ws.update(cx, |w, cx| valid(w, cx)).ok()? {
            return None;
        }
        let target = match result {
            manuscript::Jump::Original => {
                live.update(cx, |v, cx| v.confirm_click(at, cx)).ok()?;
                return Some(original);
            }
            manuscript::Jump::Blocked => return None,
            manuscript::Jump::Exact(t) => t,
            manuscript::Jump::Choose(mut options) => {
                let mut first = 0;
                loop {
                    let group = &options[first..(first + 3).min(options.len())];
                    let detail = group
                        .iter()
                        .enumerate()
                        .map(|(i, t)| {
                            format!(
                                "{}. {} · {}:{}\n{}",
                                i + 1,
                                t.path.strip_prefix(&base).unwrap_or(&t.path).display(),
                                t.line + 1,
                                t.col + 1,
                                t.excerpt
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    let mut buttons = vec!["1", "2", "3"];
                    buttons.truncate(group.len());
                    if options.len() > 3 {
                        buttons.push("More…");
                    }
                    buttons.push("Cancel");
                    let prompt = cx
                        .update(|win, cx| {
                            win.prompt(
                                gpui::PromptLevel::Info,
                                "Go to source",
                                Some(&detail),
                                &buttons,
                                cx,
                            )
                        })
                        .ok()?;
                    let chosen = prompt.await.ok()?;
                    if !ws.update(cx, |w, cx| valid(w, cx)).ok()? {
                        return None;
                    }
                    if chosen < group.len() {
                        break options.swap_remove(first + chosen);
                    }
                    if chosen != group.len() || options.len() <= 3 {
                        return None;
                    }
                    first = (first + group.len()) % options.len();
                }
            }
        };
        live.update(cx, |v, cx| v.confirm_click(at, cx)).ok()?;
        view.update(cx, |p, _| {
            p.reverse_jump = Some(Instant::now());
            p.sync_task = None;
        })
        .ok()?;
        let point = lsp::Position {
            line: target.line,
            character: target.col,
        };
        Some((
            lsp::Uri::from_file_path(target.path).ok()?,
            lsp::Range {
                start: point,
                end: point,
            },
        ))
    }))
}

struct Peek {
    image: Option<(Arc<gpui::RenderImage>, usize, f32)>,
    _job: Option<Task<()>>,
}
impl Render for Peek {
    fn render(&mut self, _win: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = v_flex();
        if let Some((image, page, height)) = &self.image {
            body = body
                .bg(cx.theme().colors().elevated_surface_background)
                .p_1()
                .rounded_md()
                .child(div().text_sm().child(format!("Page {page}")))
                .child(gpui::img(image.clone()).w(px(320.)).h(px(*height)));
        }
        body
    }
}
fn reference_hover(ed: &Editor, at: usize, cx: &mut Context<Editor>) -> Option<gpui::AnyView> {
    let buffer = ed.buffer().read(cx).as_singleton()?;
    let path = path_of(&buffer, cx)?;
    let ws = ed.workspace()?;
    let preview = ws.read(cx).items_of_type::<Preview>(cx).next()?;
    let snap = ed.buffer().read(cx).snapshot(cx);
    let pos = editor::MultiBufferOffset(at);
    if pos >= snap.len() {
        return None;
    }
    let key = manuscript::hover_key(snap.reversed_chars_at(pos), snap.chars_at(pos))?;
    let dark = cx.global::<Features>().dark_preview;
    let editor = cx.entity_id();
    let (job, server, root) = preview.update(cx, |p, cx| {
        if p.mode != Mode::Live
            || p.editor.entity_id() != editor
            || !p.live.as_ref()?.read(cx).visible()
        {
            return None;
        }
        Some((
            p.catalog_job(false, true, cx).ok()?,
            p.session.as_ref()?.server.clone(),
            path_of(&p.root, cx)?,
        ))
    })?;
    Some(
        cx.new(|cx: &mut Context<Peek>| {
            cx.on_release(|v, cx| {
                if let Some((img, _, _)) = v.image.take() {
                    cx.drop_image(img, None)
                }
            })
            .detach();
            let preview = preview.downgrade();
            let task = cx.spawn(async move |view, cx| {
                let Ok(data) = job.await else { return };
                if !data.index.contains(&path)
                    || !data
                        .index
                        .uses
                        .get(&key)
                        .is_some_and(|uses| uses.iter().any(|a| a.path.as_ref() == &path))
                {
                    return;
                }
                let Some(&(page, y)) = data.page.get(&key) else {
                    return;
                };
                let stamp = data.stamp;
                if preview
                    .update(cx, |p, cx| {
                        if p.research_stamp(cx) != stamp {
                            return false;
                        }
                        if p.research.panel.is_none() {
                            p.research.catalog = Some(data.clone());
                        }
                        true
                    })
                    .ok()
                    != Some(true)
                {
                    return;
                }
                let end = data
                    .page
                    .values()
                    .filter(|(i, top)| *i == page && *top > y + 20.)
                    .map(|p| p.1)
                    .fold(f32::INFINITY, f32::min);
                let Ok(result) = cx
                    .background_spawn(thumb(server, root, page, y, end, dark))
                    .await
                else {
                    return;
                };
                if preview.update(cx, |p, cx| p.research_stamp(cx)).ok() != Some(stamp) {
                    return;
                }
                view.update(cx, |v, cx| {
                    v.image = Some(result);
                    cx.notify();
                })
                .ok();
            });
            Peek {
                _job: Some(task),
                image: None,
            }
        })
        .into(),
    )
}

async fn thumb(
    server: Arc<LanguageServer>,
    path: PathBuf,
    page: usize,
    y: f32,
    end: f32,
    dark: bool,
) -> Result<(Arc<gpui::RenderImage>, usize, f32)> {
    let mut data = command(
        &server,
        "tinymist.exportSvg",
        vec![
            json!(path),
            json!({"pages":[page.to_string()]}),
            json!({"write":false}),
        ],
    )
    .await?
    .context("Page not available")?;
    let item = &mut data["items"][0];
    ensure!(
        item["page"].as_u64() == Some((page - 1) as u64),
        "Page changed"
    );
    let svg = item["data"].as_str().context("Missing page data")?;
    let frame = live_pages::render_page(svg, 640, None, dark)?;
    let scale = 640. / frame.size.w;
    let top = ((y * scale) as usize).saturating_sub(16);
    let bottom = (frame.height as usize)
        .min(top + 480)
        .min((end * scale) as usize);
    ensure!(bottom > top && frame.width == 640, "Invalid region");
    let pixels = frame.pixels();
    let cropped = pixels
        .get(top * 640 * 4..bottom * 640 * 4)
        .context("Incomplete page")?
        .to_vec();
    let rgba =
        image::RgbaImage::from_raw(640, (bottom - top) as u32, cropped).context("Invalid image")?;
    Ok((
        Arc::new(gpui::RenderImage::new(vec![image::Frame::new(rgba)])),
        page,
        (bottom - top) as f32 * 0.5,
    ))
}
