// SPDX-License-Identifier: GPL-3.0-or-later
//! Shared, on-demand Tinymist controls. No external UI or document IPC.
use super::writing_picker::{ask, path_prompt, select};
use super::writing_ui::{citation_choices_in_editor as pick, writing_label as t};
use super::*;
use gpui::AsyncWindowContext as Cx;

pub(super) struct TemplateTarget {
    pub(super) spec: String,
    pub(super) dir: PathBuf,
    _temporary: Option<tempfile::TempDir>,
}

pub(super) async fn gallery(
    insert: bool,
    ws: &WeakEntity<Workspace>,
    cx: &mut Cx,
) -> Result<Option<TemplateTarget>> {
    let Some(i) = pick(
        t("Typst templates", "Typstテンプレート"),
        vec![
            t("Enter a package name", "パッケージ名を入力").into(),
            t("Browse Typst Universe", "Typst Universeから探す").into(),
        ],
        ws,
        cx,
    )
    .await?
    else {
        return Ok(None);
    };
    let spec = if i == 0 {
        let Some(s) = ask(
            t("Template package", "テンプレートのパッケージ名"),
            "@preview/",
            cx,
        )
        .await?
        else {
            return Ok(None);
        };
        s
    } else {
        let text = writing_ui::citation_response(
            "https://packages.typst.org/preview/index.json".into(),
            false,
            cx,
        )
        .await?;
        let entries = cx
            .background_spawn(async move {
                let mut entries = std::collections::BTreeMap::new();
                for item in serde_json::from_str::<Vec<Value>>(&text)? {
                    if !item["template"].is_null()
                        && let (Some(name), Some(v)) =
                            (item["name"].as_str(), item["version"].as_str())
                    {
                        entries.insert(
                            name.to_owned(),
                            (
                                format!(
                                    "{}   {}",
                                    name,
                                    item["description"].as_str().unwrap_or("")
                                ),
                                format!("@preview/{name}:{v}"),
                            ),
                        );
                    }
                }
                anyhow::Ok(entries.into_values().collect::<Vec<_>>())
            })
            .await?;
        let Some(i) = pick(
            "Typst Universe",
            entries.iter().map(|e| e.0.clone()).collect(),
            ws,
            cx,
        )
        .await?
        else {
            return Ok(None);
        };
        entries[i].1.clone()
    };
    ensure!(
        regex::Regex::new(r"^@(local|preview)/[A-Za-z0-9_-]+(:[0-9]+\.[0-9]+\.[0-9]+)?$")?
            .is_match(&spec),
        "Invalid template name"
    );
    let temporary = if insert {
        Some(tempfile::tempdir()?)
    } else {
        None
    };
    let dir = if let Some(tmp) = &temporary {
        tmp.path().to_path_buf()
    } else {
        let Some(folder) = select(false, true, cx).await?.into_iter().next() else {
            return Ok(None);
        };
        cx.background_spawn(async move {
            ensure!(
                folder.is_absolute() && std::fs::read_dir(&folder)?.next().is_none(),
                "Choose an empty folder. / 空のフォルダーを選択してください。"
            );
            anyhow::Ok(folder)
        })
        .await?
    };
    Ok(Some(TemplateTarget {
        spec,
        dir,
        _temporary: temporary,
    }))
}

pub(super) async fn insert_template(
    target: TemplateTarget,
    path: PathBuf,
    data: Value,
    ws: &WeakEntity<Workspace>,
    cx: &mut Cx,
) -> Result<Value> {
    let (source, extras) = cx
        .background_spawn(async move { tinymist_data::template_source(&target.dir, &path) })
        .await?;
    if !extras.is_empty() {
        let detail = extras.join("\n");
        let confirm = ws.update_in(cx, |_, win, cx| {
            win.prompt(
                gpui::PromptLevel::Info,
                t(
                    "Insert only the source? Check relative paths to these files.",
                    "本文だけ挿入しますか？ 付属ファイルへの相対パスを確認してください。",
                ),
                Some(&detail),
                &[t("Insert", "挿入"), t("Cancel", "キャンセル")],
                cx,
            )
        })?;
        if confirm.await.ok() != Some(0) {
            return Ok(Value::Null);
        }
    }
    tinymist_data::insertion(&data, source)
}

pub(super) async fn export(mut data: Value, cx: &mut Cx) -> Result<Value> {
    let file = PathBuf::from(
        data["main"]
            .as_str()
            .or_else(|| data["file"].as_str())
            .context("Missing file")?,
    );
    let ext =
        tinymist_export::extension(data["output"].as_str().context("Missing export format")?)?;
    let Value::Array(rows) = data["rows"].take() else {
        anyhow::bail!("Missing results")
    };
    ensure!((1..=4096).contains(&rows.len()), "No export data");
    let multi = rows.len() > 1;
    let stem = file.file_stem().context("Missing name")?.to_string_lossy();
    let dest = if multi {
        select(false, true, cx)
            .await?
            .into_iter()
            .next()
            .map(|dir| dir.join(format!("{stem}-{ext}")))
    } else {
        path_prompt(
            file.parent().context("Missing folder")?,
            &format!("{stem}.{ext}"),
            cx,
        )
        .await?
    };
    let Some(dest) = dest else {
        return Ok(Value::Null);
    };
    let output = cx
        .background_spawn(async move {
            tinymist_export::save(&dest, ext, rows)?;
            anyhow::Ok(dest)
        })
        .await?;
    let actions = settings_ui::typst_features::export_actions();
    let action = match ext {
        "pdf" => actions[0],
        "png" => actions[1],
        "svg" => actions[2],
        _ => "save",
    };
    match action {
        "system" | "vez" if multi => cx.update(|_, cx| cx.open_with_system(&output))?,
        "system" => cx.update(|_, cx| cx.open_with_system(&output))?,
        "ask" if ext == "pdf" && !multi => {
            let answer = cx.update(|win, cx| {
                win.prompt(
                    gpui::PromptLevel::Info,
                    t(
                        "Open the exported PDF in Vez?",
                        "書き出したPDFをVezで開きますか？",
                    ),
                    None,
                    &[t("Open", "開く"), t("Close", "閉じる")],
                    cx,
                )
            })?;
            if answer.await.ok() == Some(0) {
                return Ok(json!({"pdf":output}));
            }
        }
        "vez" if ext == "pdf" => return Ok(json!({"pdf":output})),
        "vez" => return Ok(json!({"open":output})),
        _ => {}
    }
    Ok(Value::Null)
}

async fn choose_font(data: &Value, ws: &WeakEntity<Workspace>, cx: &mut Cx) -> Result<Value> {
    let (all, used) = tinymist_data::fonts(data);
    ensure!(!all.is_empty(), "No fonts / フォントが見つかりません。");
    let names = if used.is_empty() || used.len() == all.len() {
        all
    } else {
        match pick(
            t("Typst fonts", "Typst のフォント"),
            vec![
                t("All fonts", "すべてのフォント").into(),
                t("Used in document", "原稿で使用中").into(),
            ],
            ws,
            cx,
        )
        .await?
        {
            Some(0) => all,
            Some(_) => used,
            None => return Ok(Value::Null),
        }
    };
    let recv = ws.update_in(cx, |ws, win, cx| {
        writing_picker::pick_list(
            ws,
            win,
            cx,
            t("Insert font name", "フォント名を挿入"),
            names.clone(),
            true,
        )
    })?;
    let Ok(Some(i)) = recv.recv().await else {
        return Ok(Value::Null);
    };
    tinymist_data::insertion(data, json!(names[i]).to_string())
}

pub(super) async fn show(
    mode: &str,
    data: Value,
    ws: &WeakEntity<Workspace>,
    cx: &mut Cx,
) -> Result<Value> {
    match mode {
        "tm-font" => choose_font(&data, ws, cx).await,
        "tm-label" => {
            let names = tinymist_data::labels(&data);
            ensure!(!names.is_empty(), "No labels / ラベルが見つかりません。");
            let Some(i) = pick(t("Document labels", "原稿のラベル"), names.clone(), ws, cx).await?
            else {
                return Ok(Value::Null);
            };
            tinymist_data::insertion(
                &data,
                tinymist_data::reference(&names[i], data["afterAt"] == true),
            )
        }
        "tm-symbol" => {
            let mut seen = std::collections::HashSet::new();
            let mut symbols = Vec::new();
            let mut labels = Vec::new();
            for row in data["rows"].as_array().context("No symbols")? {
                let (Some(id), Some(value)) = (
                    row["id"].as_str().and_then(|s| s.strip_prefix("sym.")),
                    row["value"].as_str(),
                ) else {
                    continue;
                };
                if !seen.insert(id) || id.is_empty() {
                    continue;
                }
                labels.push(format!(
                    "{value}    sym.{id}    {}",
                    row["category"].as_str().unwrap_or("")
                ));
                symbols.push((id, value));
            }
            ensure!(!labels.is_empty(), "No symbols / 記号が見つかりません。");
            let Some(i) = pick(t("Insert symbol", "記号を挿入"), labels, ws, cx).await? else {
                return Ok(Value::Null);
            };
            let (id, value) = symbols[i];
            let mut options = vec![value.to_owned(), format!("#sym.{id}"), id.to_owned()];
            let Some(k) = pick(t("Insert as", "挿入する形式"), options.clone(), ws, cx).await?
            else {
                return Ok(Value::Null);
            };
            tinymist_data::insertion(&data, options.swap_remove(k))
        }
        "tm-package" | "tm-create-package" => {
            let base = PathBuf::from(
                data["packageDir"]
                    .as_str()
                    .context("Missing package folder")?,
            );
            ensure!(base.is_absolute(), "Invalid package folder");
            let root = base.join("local");
            if mode == "tm-create-package" {
                let Some(name) =
                    ask(t("Local package name", "ローカルパッケージ名"), "", cx).await?
                else {
                    return Ok(Value::Null);
                };
                ensure!(
                    regex::Regex::new("^[a-z][a-z0-9-]{0,59}$")?.is_match(&name),
                    "Invalid package name"
                );
                return cx.background_spawn(async move{
                    std::fs::create_dir_all(&root)?;
                    ensure!(preview_root::plain(&base,&root),"Invalid path");
                    let parent=root.join(&name);
                    if !parent.try_exists()?{std::fs::create_dir(&parent)?}
                    ensure!(preview_root::plain(&root,&parent),"Invalid path");
                    let dir=parent.join("0.1.0");
                    std::fs::create_dir(&dir)?;
                    writing_files::create(&dir.join("typst.toml"),&["toml"],format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nentrypoint = \"lib.typ\"\n").as_bytes())?;
                    let file=dir.join("lib.typ");
                    writing_files::create(&file,&["typ"],b"#let example = [Hello]\n")?;
                    Ok(json!({"open":file}))
                }).await;
            }
            let items = cx
                .background_spawn(async move { tinymist_data::local_packages(&base) })
                .await?;
            ensure!(
                !items.is_empty(),
                "No local packages / ローカルパッケージがありません。"
            );
            let Some(i) = pick(
                t("Local packages", "ローカルパッケージ"),
                items.iter().map(|v| v.0.clone()).collect(),
                ws,
                cx,
            )
            .await?
            else {
                return Ok(Value::Null);
            };
            Ok(json!({"open":items[i].1}))
        }
        _ => anyhow::bail!("Unsupported Tinymist response"),
    }
}
