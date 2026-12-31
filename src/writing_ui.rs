// SPDX-License-Identifier: GPL-3.0-or-later
// Reuse Zed's focus, selection, project, dialogs and undo stack on all platforms.
use super::*;
pub(super) use ui::vez_i18n::text as writing_label;

struct TableEditor {
    folder: PathBuf,
    table: writing_table::Table,
    row: usize,
    col: usize,
    field: Entity<Editor>,
    error: Option<String>,
    result: smol::channel::Sender<Option<String>>,
    changed: bool,
}
impl EventEmitter<gpui::DismissEvent> for TableEditor {}
impl workspace::ModalView for TableEditor {}
impl Focusable for TableEditor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}
impl TableEditor {
    fn commit(&mut self, cx: &App) {
        let s = self.field.read(cx).text(cx);
        if self.table.rows[self.row][self.col] != s {
            self.table.rows[self.row][self.col] = s;
            self.changed = true;
        }
    }
    fn show(&mut self, r: usize, c: usize, win: &mut Window, cx: &mut Context<Self>) {
        self.row = r.min(self.table.rows.len() - 1);
        self.col = c.min(self.table.rows[0].len() - 1);
        let value = self.table.rows[self.row][self.col].clone();
        self.field.update(cx, |e, cx| e.set_text(value, win, cx));
        win.focus(&self.field.focus_handle(cx), cx);
        self.error = None;
        cx.notify();
    }
    fn action(&mut self, action: &str, win: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        if action == "cancel" {
            cx.emit(gpui::DismissEvent);
            return Ok(());
        }
        self.commit(cx);
        let (mut r, mut c) = (self.row, self.col);
        let (n, m) = (self.table.rows.len(), self.table.rows[0].len());
        let mut edited = true;
        match action {
            "save" => {
                let code = self.table.source()?;
                let dialog = cx.prompt_for_new_path(&self.folder, Some("table.typ"));
                cx.spawn_in(win, async move |this, cx| {
                    let result: Result<()> = async {
                        let Some(dest) = dialog.await?? else {
                            return Ok(());
                        };
                        cx.background_spawn(async move {
                            writing_files::create(&dest, &["typ"], code.as_bytes())
                        })
                        .await
                    }
                    .await;
                    this.update(cx, |v, cx| {
                        v.error = result.err().map(|e| e.to_string());
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
                return Ok(());
            }
            "paste" => {
                let s = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .context("Copy a range of cells first.")?;
                let values = writing_table::Table::import(&s, '\t')?;
                self.table.paste(r, c, values)?;
            }
            "csv" => {
                let select = cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: None,
                });
                cx.spawn_in(win, async move |this, cx| {
                    let read: Result<_> = async {
                        let Some(path) = select.await??.and_then(|v| v.into_iter().next()) else {
                            return Ok(None);
                        };
                        cx.background_spawn(async move {
                            let sep = match path
                                .extension()
                                .and_then(|e| e.to_str())
                                .unwrap_or("")
                                .to_ascii_lowercase()
                                .as_str()
                            {
                                "csv" => ',',
                                "tsv" => '\t',
                                _ => anyhow::bail!("Choose a CSV or TSV file."),
                            };
                            Ok(Some(writing_table::Table::import(
                                &writing_files::read(&path)?,
                                sep,
                            )?))
                        })
                        .await
                    }
                    .await;
                    this.update_in(cx, |v, win, cx| {
                        v.commit(cx);
                        match read.and_then(|data| {
                            if let Some(rows) = data {
                                v.table.paste(r, c, rows)?;
                                v.changed = true;
                            }
                            Ok(())
                        }) {
                            Ok(()) => v.show(r, c, win, cx),
                            Err(e) => {
                                v.error = Some(e.to_string());
                                cx.notify();
                            }
                        }
                    })
                    .ok();
                })
                .detach();
                return Ok(());
            }
            "row" => {
                self.table.resize(n + 1, m)?;
                self.table.rows[r + 1..].rotate_right(1);
                r += 1;
            }
            "column" => {
                self.table.resize(n, m + 1)?;
                for row in &mut self.table.rows {
                    row[c + 1..].rotate_right(1)
                }
                c += 1;
            }
            "delete-row" if n > 1 && self.table.merges.is_empty() => {
                self.table.rows.remove(r);
            }
            "delete-column" if m > 1 && self.table.merges.is_empty() => {
                for row in &mut self.table.rows {
                    row.remove(c);
                }
            }
            "transpose" => {
                self.table.transpose()?;
                std::mem::swap(&mut r, &mut c);
            }
            "header" => self.table.header = !self.table.header,
            "border" => {
                self.table.rule = match self.table.rule.as_str() {
                    "0" => "0.5",
                    "0.5" => "1",
                    "1" => "1.5",
                    "1.5" => "2",
                    _ => "0",
                }
                .to_string()
            }
            "align" => {
                self.table.align = match self.table.align.as_str() {
                    "auto" => "left",
                    "left" => "center",
                    "center" => "right",
                    _ => "auto",
                }
                .to_string()
            }
            "unmerge" => self.table.merges.clear(),
            "caption" | "label" | "fill" | "merge" => {
                use writing_picker::Input;
                let (input, initial) = match action {
                    "caption" => (Input::Caption, self.table.caption.clone()),
                    "fill" => (Input::Color, self.table.fill.clone()),
                    "merge" => (Input::Merge, "1,2".to_string()),
                    _ => (Input::Label, self.table.label.clone()),
                };
                cx.spawn(async move |this, cx| {
                    let value = input.ask(initial, cx).await;
                    this.update(cx, |v, cx| {
                        v.error = (|| -> Result<()> {
                            let Some(value) = value? else { return Ok(()) };
                            match input {
                                Input::Caption => v.table.caption = value,
                                Input::Color => {
                                    v.table.fill = value.trim_start_matches('#').to_string()
                                }
                                Input::Merge => {
                                    let (h, w) =
                                        value.split_once(',').context("Enter rows, columns")?;
                                    let (h, w) =
                                        (h.trim().parse::<usize>()?, w.trim().parse::<usize>()?);
                                    ensure!(
                                        (1..=n - r).contains(&h) && (1..=m - c).contains(&w),
                                        "Outside the table"
                                    );
                                    v.table.merges.push([r, c, r + h - 1, c + w - 1]);
                                    if let Err(e) = v.table.source() {
                                        v.table.merges.pop();
                                        return Err(e);
                                    }
                                }
                                _ => v.table.label = value,
                            }
                            v.changed = true;
                            Ok(())
                        })()
                        .err()
                        .map(|e| e.to_string());
                        cx.notify()
                    })
                    .ok();
                })
                .detach();
                return Ok(());
            }
            "up" => {
                edited = false;
                r = r.saturating_sub(6);
            }
            "down" => {
                edited = false;
                r += 6;
            }
            "left" => {
                edited = false;
                c = c.saturating_sub(4);
            }
            "right" => {
                edited = false;
                c += 4;
            }
            "apply" | "copy" => {
                let source = self.table.source()?;
                if action == "copy" {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(source));
                } else {
                    let _ = self.result.try_send(Some(source));
                    cx.emit(gpui::DismissEvent);
                }
                return Ok(());
            }
            "more" if !self.changed => {
                let _ = self.result.try_send(None);
                cx.emit(gpui::DismissEvent);
                return Ok(());
            }
            _ => anyhow::bail!(
                "{}",
                writing_label(
                    "Keep at least one cell and clear merged cells before resizing.",
                    "結合を解除し、1行1列以上を残してください。"
                )
            ),
        }
        self.changed |= edited;
        self.show(r, c, win, cx);
        Ok(())
    }
    fn button(
        &self,
        key: &'static str,
        title: impl Into<gpui::SharedString>,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(key, title).on_click(cx.listener(move |v, _, win, cx| {
            if let Err(e) = v.action(key, win, cx) {
                v.error = Some(e.to_string());
                cx.notify()
            }
        }))
    }
}
impl Render for TableEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = writing_label;
        let (n, m) = (self.table.rows.len(), self.table.rows[0].len());
        let bar = h_flex()
            .gap_1()
            .child(self.button("paste", t("Paste cells", "セルを貼り付け"), cx))
            .child(self.button("csv", "CSV / TSV", cx))
            .child(self.button("row", t("Add row", "行を追加"), cx))
            .child(self.button("column", t("Add column", "列を追加"), cx))
            .child(self.button("delete-row", t("Delete row", "行を削除"), cx))
            .child(self.button("delete-column", t("Delete column", "列を削除"), cx))
            .child(self.button("transpose", t("Transpose", "行列を入れ替え"), cx));
        let style = h_flex()
            .gap_1()
            .child(self.button(
                "header",
                if self.table.header {
                    t("Header ✓", "見出し ✓")
                } else {
                    t("Header", "見出し")
                },
                cx,
            ))
            .child(self.button(
                "border",
                format!("{} {} pt", t("Border", "罫線"), self.table.rule),
                cx,
            ))
            .child(self.button(
                "align",
                format!("{} {}", t("Align", "配置"), self.table.align),
                cx,
            ))
            .child(self.button("merge", t("Merge", "結合"), cx))
            .child(self.button("unmerge", t("Unmerge all", "結合を解除"), cx))
            .child(self.button("fill", t("Color", "背景色"), cx))
            .child(self.button("caption", t("Caption", "表題"), cx))
            .child(self.button("label", t("Label", "ラベル"), cx));
        let mut grid = v_flex().w_full();
        // At most 24 visible cells share a single text editor, even on a 50,000-cell sheet.
        for r in (self.row / 6 * 6)..(self.row / 6 * 6 + 6).min(n) {
            let mut row = h_flex().w_full();
            for c in (self.col / 4 * 4)..(self.col / 4 * 4 + 4).min(m) {
                let active = (r, c) == (self.row, self.col);
                let value = self.table.rows[r][c]
                    .chars()
                    .take(64)
                    .collect::<String>()
                    .replace('\n', " ");
                let cell = div()
                    .id(("sheet-cell", r * 100 + c))
                    .w(px(164.))
                    .h(px(30.))
                    .px_1()
                    .overflow_hidden()
                    .border_1()
                    .border_color(if active {
                        cx.theme().colors().border_focused
                    } else {
                        cx.theme().colors().border
                    })
                    .cursor_pointer()
                    .child(Label::new(value))
                    .on_click(cx.listener(move |v, _, win, cx| {
                        v.commit(cx);
                        v.show(r, c, win, cx);
                    }));
                row = row.child(cell)
            }
            grid = grid.child(row);
        }
        let pages = h_flex()
            .gap_2()
            .child(Label::new(format!(
                "{} {}/{}   {} {}/{}",
                t("Row", "行"),
                self.row + 1,
                n,
                t("Column", "列"),
                self.col + 1,
                m
            )))
            .child(self.button("up", "↑", cx))
            .child(self.button("down", "↓", cx))
            .child(self.button("left", "←", cx))
            .child(self.button("right", "→", cx));
        let mut footer = h_flex()
            .gap_2()
            .child(self.button("cancel", t("Cancel", "キャンセル"), cx))
            .child(self.button("apply", t("Apply table", "表を反映"), cx))
            .child(self.button("save", t("Save .typ", ".typに保存"), cx))
            .child(self.button("copy", t("Copy Typst", "Typstをコピー"), cx));
        if has_windows_tools()
            && !self.changed
            && self.field.read(cx).text(cx) == self.table.rows[self.row][self.col]
        {
            footer = footer.child(self.button(
                "more",
                t("Windows table editor", "Windows版の表エディタ"),
                cx,
            ));
        }
        v_flex()
            .w(px(720.))
            .p_3()
            .gap_2()
            .bg(cx.theme().colors().editor_background)
            .rounded_md()
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(gpui::DismissEvent)))
            .capture_key_down(cx.listener(|v, event: &gpui::KeyDownEvent, win, cx| {
                if event.keystroke.key == "escape" {
                    let composing = v.field.clone();
                    if composing
                        .update(cx, |e, cx| {
                            gpui::EntityInputHandler::marked_text_range(e, win, cx)
                        })
                        .is_none()
                    {
                        cx.stop_propagation();
                        cx.emit(gpui::DismissEvent);
                    }
                }
            }))
            .child(bar)
            .child(style)
            .child(pages)
            .child(
                div()
                    .border_1()
                    .border_color(cx.theme().colors().border_focused)
                    .p_1()
                    .h(px(58.))
                    .child(self.field.clone()),
            )
            .child(grid)
            .when_some(self.error.clone(), |v, msg| {
                v.child(Label::new(msg).color(Color::Error))
            })
            .child(footer)
    }
}

pub(super) async fn edit_table(
    mut input: Value,
    insert: bool,
    ws: &WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<Value> {
    let Value::String(text) = input["text"].take() else {
        anyhow::bail!("Missing table text")
    };
    let a = input["start"].as_u64().context("Missing selection")? as usize;
    let b = input["end"].as_u64().context("Missing selection")? as usize;
    let (text, range, table) = cx
        .background_spawn(async move {
            let (table, range) = if !insert && let Some(found) = writing_table::Table::at(&text, a)?
            {
                found
            } else {
                ensure!(
                    insert || a == b && figures::blank_markup(&text, a),
                    "{}",
                    writing_label(
                        "Move the cursor to a blank line or an editable table.",
                        "空行または編集可能な表にカーソルを置いてください。"
                    )
                );
                (writing_table::Table::new(vec![vec![String::new()]]), a..b)
            };
            anyhow::Ok((text, range, table))
        })
        .await?;
    let folder = PathBuf::from(input["file"].as_str().context("Missing file")?)
        .parent()
        .context("Missing folder")?
        .to_owned();
    let (send, receive) = smol::channel::bounded(1);
    ws.update_in(cx, |ws, win, cx| {
        ws.toggle_modal(win, cx, move |win, cx| {
            let field = cx.new(|cx| {
                let mut editor = Editor::multi_line(win, cx);
                editor.set_text(table.rows[0][0].clone(), win, cx);
                editor
            });
            TableEditor {
                folder,
                table,
                field,
                row: 0,
                col: 0,
                error: None,
                result: send,
                changed: false,
            }
        });
    })?;
    match receive.recv().await {
        Err(_) => Ok(Value::Null),
        #[cfg(not(windows))]
        Ok(None) => Ok(Value::Null),
        #[cfg(windows)]
        Ok(None) => {
            if insert {
                let file = PathBuf::from(input["file"].as_str().context("Missing file")?);
                let root = PathBuf::from(input["root"].as_str().context("Missing root")?);
                let code = windows_tools::insert_dialog("table", &file, &root).await?;
                if code.is_empty() {
                    return Ok(Value::Null);
                }
                Ok(json!({"start":a,"end":b,"text":code}))
            } else {
                input["start"] = json!(text[..a].encode_utf16().count());
                input["end"] = json!(text[..b].encode_utf16().count());
                input["text"] = Value::String(text);
                windows_tools::request("grid", input).await
            }
        }
        Ok(Some(mut code)) => {
            if range.start > 0 && !text[..range.start].ends_with('\n') {
                code.insert(0, '\n')
            }
            if !text[range.end..].starts_with('\n') {
                code.push('\n')
            }
            Ok(json!({"start":range.start,"end":range.end,"text":code}))
        }
    }
}

pub(super) async fn citation_choices_in_editor(
    title: &'static str,
    labels: Vec<String>,
    ws: &WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<Option<usize>> {
    ensure!(
        !labels.is_empty(),
        "{}",
        writing_label("No references found.", "該当する文献がありません。")
    );
    let choice = ws.update_in(cx, |ws, win, cx| {
        writing_picker::pick(ws, win, cx, title, labels)
    })?;
    Ok(choice.recv().await.ok().flatten())
}
const ZOTERO_ITEMS: &str = "http://127.0.0.1:23119/api/users/0/items";
pub(super) async fn citation_response(
    url: String,
    local: bool,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<String> {
    use http_client::{HttpRequestExt, RedirectPolicy};
    let client = cx.update(|_, cx| cx.http_client())?;
    let templates = url == "https://packages.typst.org/preview/index.json";
    let compound = url.starts_with("https://pubchem.ncbi.nlm.nih.gov/rest/pug/compound/name/");
    if local {
        ensure!(
            url.starts_with(ZOTERO_ITEMS) && client.proxy().is_none(),
            "Local Zotero requires a direct connection."
        );
    } else {
        ensure!(
            templates || compound || url.starts_with("https://doi.org/"),
            "Unknown lookup service"
        );
    }
    cx.background_spawn(async move {
        let mut req = http_client::Request::get(url);
        if !local && !compound && !templates {
            req = req
                .header("Accept", "application/x-bibtex")
                .follow_redirects(RedirectPolicy::FollowLimit(4));
        }
        let req = req
            .timeout(Duration::from_secs(if local { 5 } else { 15 }))
            .body(http_client::AsyncBody::empty())?;
        let reply = client.send(req).await?;
        ensure!(
            reply.status().is_success(),
            "Lookup failed ({})",
            reply.status()
        );
        Ok(String::from_utf8(
            compiler::read_limited(
                reply.into_body(),
                if templates { 16 << 20 } else { 2 << 20 },
            )
            .await?,
        )?)
    })
    .await
}
pub(super) async fn choose_file(cx: &mut gpui::AsyncWindowContext) -> Result<Option<PathBuf>> {
    let prompt = cx.update(|_, cx| {
        cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        })
    })?;
    Ok(prompt.await??.and_then(|paths| paths.into_iter().next()))
}

async fn reference_pdf(
    lib: Arc<writing_library::Library>,
    index: usize,
    key: String,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<Value> {
    if let Ok(path) = lib.pdf(&lib.targets[index], &key) {
        return Ok(json!({"pdf":path}));
    }
    let t = writing_label;
    let answer = cx
        .update(|win, cx| {
            win.prompt(
                gpui::PromptLevel::Info,
                t("Attach a local PDF?", "この文献にPDFを添付しますか？"),
                Some(&format!(
                    "{} {key}.pdf",
                    t(
                        "A copy will be saved beside the bibliography as",
                        "参考文献ファイルと同じフォルダーにコピーを保存します。"
                    )
                )),
                &[t("Choose PDF", "PDFを選択"), t("Cancel", "キャンセル")],
                cx,
            )
        })?
        .await?;
    if answer != 0 {
        return Ok(Value::Null);
    }
    let Some(file) = choose_file(cx).await? else {
        return Ok(Value::Null);
    };
    let path = cx
        .background_spawn(async move { lib.attach(&lib.targets[index], &key, &file) })
        .await?;
    Ok(json!({"pdf":path}))
}

async fn zotero_pdf(key: &str, cx: &mut gpui::AsyncWindowContext) -> Result<Option<PathBuf>> {
    let data = citation_response(
        format!("{ZOTERO_ITEMS}/{key}/children?itemType=attachment&limit=15"),
        true,
        cx,
    )
    .await?;
    for child in serde_json::from_str::<Vec<Value>>(&data)? {
        if child["data"]["contentType"] != "application/pdf" {
            continue;
        }
        let Some(id) = child["key"].as_str().filter(|id| {
            id.len() == 8
                && id
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        }) else {
            continue;
        };
        let value =
            citation_response(format!("{ZOTERO_ITEMS}/{id}/file/view/url"), true, cx).await?;
        let Ok(uri) = url::Url::parse(value.trim()) else {
            continue;
        };
        if uri.scheme() == "file"
            && uri.host().is_none()
            && let Ok(file) = uri.to_file_path()
            && file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
            && !file.to_string_lossy().starts_with("//")
            && !file.to_string_lossy().starts_with(r"\\")
        {
            return Ok(Some(file));
        }
    }
    Ok(None)
}

async fn citation_lookup(
    zotero: &mut Option<String>,
    kind: &str,
    lib: &writing_library::Library,
    items: &[writing_library::Entry],
    ws: &WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<Option<writing_library::Entry>> {
    use writing_picker::Input;
    let auto = kind.starts_with("doi-");
    let mut id = None;
    let raw = match kind {
        "import" => {
            let select = cx.update(|_, cx| {
                cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: None,
                })
            })?;
            let Some(path) = select.await??.and_then(|p| p.into_iter().next()) else {
                return Ok(None);
            };
            ensure!(
                path.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("bib")),
                "Choose a BibTeX file."
            );
            cx.background_spawn(async move { writing_files::read(&path) })
                .await?
        }
        "zotero" => {
            let Some(query) = Input::Zotero
                .ask(String::new(), cx)
                .await?
                .filter(|s| !s.is_empty())
            else {
                return Ok(None);
            };
            let mut url = url::Url::parse(&format!("{ZOTERO_ITEMS}/top?limit=30"))?;
            url.query_pairs_mut().append_pair("q", &query);
            let data = citation_response(url.into(), true, cx).await?;
            let found: Vec<Value> = serde_json::from_str(&data)?;
            let entries: Vec<_> = found
                .iter()
                .filter_map(|v| {
                    let key = v["key"].as_str()?;
                    if key.len() != 8
                        || !key
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                    {
                        return None;
                    }
                    Some((
                        key,
                        format!(
                            "{}   {}",
                            v["data"]["title"].as_str().unwrap_or(key),
                            v["meta"]["creatorSummary"].as_str().unwrap_or("")
                        ),
                    ))
                })
                .collect();
            let Some(i) = citation_choices_in_editor(
                "Zotero",
                entries.iter().map(|v| v.1.clone()).collect(),
                ws,
                cx,
            )
            .await?
            else {
                return Ok(None);
            };
            *zotero = Some(entries[i].0.to_owned());
            citation_response(
                format!("{ZOTERO_ITEMS}/{}?format=bibtex", entries[i].0),
                true,
                cx,
            )
            .await?
        }
        _ => {
            let target = if auto {
                let Some(doi) = lib.pasted_doi() else {
                    return Ok(None);
                };
                doi
            } else {
                let Some(query) = Input::Doi
                    .ask(String::new(), cx)
                    .await?
                    .filter(|q| !q.is_empty())
                else {
                    return Ok(None);
                };
                let arxiv = regex::Regex::new(
                    r"(?i)^(?:arxiv:|https?://arxiv\.org/abs/)?(\d{4}\.\d{4,5})(?:v\d+)?$",
                )?;
                let value = arxiv
                    .captures(&query)
                    .map(|c| format!("10.48550/arxiv.{}", &c[1]))
                    .unwrap_or(query);
                writing_library::doi(&value).context("Enter a DOI or an arXiv ID.")?
            };
            if let Some(e) = items.iter().find(|e| e.doi == target) {
                return Ok(Some(e.clone()));
            }
            let mut url = url::Url::parse("https://doi.org/")?;
            url.path_segments_mut().unwrap().extend(target.split('/'));
            id = Some(target);
            citation_response(url.into(), false, cx).await?
        }
    };
    let mut found = cx
        .background_spawn(async move { writing_library::parse(&raw) })
        .await?;
    if let Some(doi) = id {
        found.retain(|row| row.doi == doi);
    }
    let index = if auto {
        ensure!(
            found.len() == 1,
            "No matching record. The pasted DOI was kept."
        );
        0
    } else {
        let title = writing_label(
            "Choose a reference to add and cite",
            "追加して引用する文献を選択",
        );
        let Some(i) =
            citation_choices_in_editor(title, found.iter().map(|e| e.display()).collect(), ws, cx)
                .await?
        else {
            return Ok(None);
        };
        i
    };
    Ok(Some(found.swap_remove(index)))
}

pub(super) async fn citation_tool(
    mode: &str,
    mut data: Value,
    ws: &WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
    source_current: impl Fn(&App) -> bool,
) -> Result<Value> {
    use writing_library::Library;
    let t = writing_label;
    let auto = mode.starts_with("doi-");
    data["autoDoi"] = json!(auto);
    let raw = data["text"].take();
    let mut request = data.clone();
    request["text"] = raw;
    let lib = Arc::new(
        cx.background_spawn(async move { Library::inspect(request) })
            .await?,
    );
    let index = if lib.targets.len() > 1 {
        let paths = lib
            .targets
            .iter()
            .map(|p| {
                p.strip_prefix(&lib.root)
                    .unwrap_or(p)
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        let Some(i) = citation_choices_in_editor(
            t("Choose a bibliography", "参考文献ファイルを選択"),
            paths,
            ws,
            cx,
        )
        .await?
        else {
            return Ok(Value::Null);
        };
        i
    } else {
        0
    };
    let bib = &lib.targets[index];
    let writable = bib
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("bib"));
    let owner = lib.clone();
    let items = cx
        .background_spawn(async move { owner.entries(&owner.targets[index]) })
        .await?;
    let typst = lib
        .file
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("typ"));
    let mut selected = vec![];
    let mut choice = mode;
    if mode == "reference" {
        let key = lib.key_at();
        ensure!(
            items.iter().any(|e| e.key == key),
            "{}",
            t(
                "Place the cursor on a citation key.",
                "引用キーにカーソルを置いてください。"
            )
        );
        return reference_pdf(lib.clone(), index, key.to_owned(), cx).await;
    } else if !auto {
        let mut actions = Vec::new();
        if typst {
            actions.push(("list", t("Insert bibliography", "参考文献一覧を挿入")));
        }
        if !items.is_empty() {
            actions.push(("pdf", t("Open or attach a PDF", "文献PDFを開く・添付する")));
        }
        if writable {
            actions.extend([
                ("lookup", "DOI / arXiv"),
                ("zotero", "Zotero"),
                (
                    "import",
                    t("Import from a .bib file", "別の .bib から取り込む"),
                ),
            ]);
        }
        if !items.is_empty() {
            actions.push((
                "multiple",
                t("Cite multiple references", "複数の文献を引用"),
            ));
        }
        if writable && has_windows_tools() {
            actions.push((
                "advanced",
                t("Windows citation manager", "Windows版の文献管理"),
            ));
        }
        let refs: Vec<_> = items
            .iter()
            .filter(|e| mode != "uncited" || !lib.used.contains(&e.key))
            .collect();
        let title = if mode == "uncited" && lib.uncertain {
            t(
                "Possibly uncited · dynamic references may be missing",
                "未引用の候補（動的な引用は未確認）",
            )
        } else if mode == "uncited" {
            t("Uncited references", "未引用の文献")
        } else {
            t(
                "Find by title, author, year, key or DOI",
                "タイトル・著者・年・キー・DOIで検索",
            )
        };
        let labels = refs
            .iter()
            .map(|e| e.display())
            .chain(actions.iter().map(|e| e.1.to_string()))
            .collect();
        let Some(i) = citation_choices_in_editor(title, labels, ws, cx).await? else {
            return Ok(Value::Null);
        };
        if let Some(e) = refs.get(i) {
            selected.push(e.key.clone());
        } else {
            choice = actions[i - refs.len()].0;
        }
        if choice == "pdf" {
            let Some(i) = citation_choices_in_editor(
                t("Choose a reference", "文献を選択"),
                items.iter().map(|r| r.display()).collect(),
                ws,
                cx,
            )
            .await?
            else {
                return Ok(Value::Null);
            };
            return reference_pdf(lib.clone(), index, items[i].key.clone(), cx).await;
        }
        if choice == "multiple" {
            let mut picked = vec![false; refs.len()];
            loop {
                let mut rows = vec![format!(
                    "{} ({})",
                    t("Insert selected references", "選択した文献を挿入"),
                    selected.len()
                )];
                rows.extend(
                    refs.iter().enumerate().map(|(i, e)| {
                        format!("{}{}", if picked[i] { "✓ " } else { "" }, e.display())
                    }),
                );
                let Some(i) = citation_choices_in_editor(title, rows, ws, cx).await? else {
                    return Ok(Value::Null);
                };
                if i == 0 {
                    if selected.is_empty() {
                        return Ok(Value::Null);
                    }
                    break;
                }
                let k = refs[i - 1].key.clone();
                picked[i - 1] = !picked[i - 1];
                if picked[i - 1] {
                    selected.push(k)
                } else {
                    selected.retain(|v| v != &k)
                }
            }
        }
    }
    #[cfg(windows)]
    if choice == "advanced" {
        data["start"] = json!(lib.text[..lib.start].encode_utf16().count());
        data["end"] = json!(lib.text[..lib.end].encode_utf16().count());
        data["text"] = Value::String(
            Arc::try_unwrap(lib)
                .ok()
                .context("Reference list still in use")?
                .text,
        );
        return windows_tools::request(mode, data).await;
    }
    if choice == "list" {
        return Ok(json!({"start":lib.start,"end":lib.end,"text":lib.bibliography(bib,false)?}));
    }
    if selected.is_empty() {
        let mut zotero = None;
        let Some(row) = citation_lookup(&mut zotero, choice, &lib, &items, ws, cx).await? else {
            return Ok(Value::Null);
        };
        if let Some(found) = items
            .iter()
            .find(|e| !row.doi.is_empty() && row.doi == e.doi)
        {
            selected.push(found.key.clone())
        } else {
            // A shared bibliography has its own lifetime and may be cited from other files.
            // Obtain explicit consent before the first persistent write from a DOI paste.
            if auto {
                if !ws.update(cx, |_, cx| source_current(cx))? {
                    return Ok(Value::Null);
                }
                let detail = format!(
                    "{}\n{}\n\n{}",
                    row.display(),
                    bib.display(),
                    t(
                        "Undo restores the pasted DOI in your document. The bibliography entry stays in the file.",
                        "原稿で取り消すと、貼り付けた DOI に戻ります。文献ファイルには登録内容が残ります。"
                    )
                );
                let answer = cx
                    .update(|win, cx| {
                        win.prompt(
                            gpui::PromptLevel::Info,
                            t(
                                "Add this reference to the bibliography file?",
                                "文献ファイルにこの文献を登録しますか？",
                            ),
                            Some(&detail),
                            &[
                                t("Add reference", "登録する"),
                                t("Keep DOI as text", "DOI のままにする"),
                            ],
                            cx,
                        )
                    })?
                    .await;
                if !matches!(answer, Ok(0)) {
                    return Ok(Value::Null);
                }
            }
            let (current, busy) = ws.update(cx, |ws, cx| {
                (
                    source_current(cx),
                    ws.project()
                        .read(cx)
                        .opened_buffers(cx)
                        .into_iter()
                        .any(|b| {
                            b.read(cx)
                                .file()
                                .and_then(|f| f.as_local())
                                .map(|f| f.abs_path(cx))
                                .as_ref()
                                == Some(bib)
                                && (b.read(cx).is_dirty()
                                    || b.read(cx).has_conflict()
                                    || b.read(cx).read_only())
                        }),
                )
            })?;
            if !current {
                return Ok(Value::Null);
            }
            ensure!(
                !busy,
                "{}",
                t(
                    "Save the bibliography and resolve any conflicts first.",
                    "文献ファイルを保存し、競合があれば解消してください。"
                )
            );
            let owner = lib.clone();
            let key = cx
                .background_spawn(async move { owner.append(&owner.targets[index], &row) })
                .await?;
            selected.push(key);
        }
        if let Some(id) = zotero
            && lib.pdf(bib, &selected[0]).is_err()
        {
            let result:Result<()>=async{
                if let Some(path)=zotero_pdf(&id,cx).await?{
                    let confirm=cx.update(|win,cx|win.prompt(gpui::PromptLevel::Info,
                        t("Copy the Zotero PDF next to the bibliography?","ZoteroのPDFを参考文献ファイルと同じフォルダーにコピーしますか？"),
                        path.to_str(),&[t("Copy","コピー"),t("Skip","スキップ")],cx))?.await?;
                    if confirm==0 {
                        let owner=lib.clone();let key=selected[0].clone();
                        cx.background_spawn(async move {owner.attach(&owner.targets[index],&key,&path)}).await?;
                    }
                }
                Ok(())
            }.await;
            if let Err(e) = result {
                ws.update(cx, |ws, cx| ws.show_error(e, cx))?;
            }
        }
    }
    let append = if typst && lib.at_root && lib.declared == 0 {
        auto || cx
            .update(|win, cx| {
                win.prompt(
                    gpui::PromptLevel::Info,
                    t(
                        "Add the bibliography at the end of this document?",
                        "原稿の末尾に参考文献一覧を追加しますか？",
                    ),
                    None,
                    &[
                        t("Add bibliography", "一覧を追加"),
                        t("Insert citation only", "引用のみ"),
                    ],
                    cx,
                )
            })?
            .await
            .ok()
            == Some(0)
    } else {
        false
    };
    lib.citation(&selected, mode == "doi-only", append.then_some(bib))
}
