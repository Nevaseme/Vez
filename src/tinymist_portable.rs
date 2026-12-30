// SPDX-License-Identifier: GPL-3.0-or-later
//! Consume the same Tinymist replies as the Windows tool dialogs.
use super::writing_portable::{ask, path_prompt, select};
use super::writing_ui::{citation_choices_in_editor as pick, writing_label as t};
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use gpui::AsyncWindowContext as Cx;

pub(super) async fn gallery(ws: &WeakEntity<Workspace>, cx: &mut Cx) -> Result<Value> {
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
        return Ok(Value::Null);
    };
    let spec = if i == 0 {
        let Some(s) = ask(
            t("Template package", "テンプレートのパッケージ名"),
            "@preview/",
            cx,
        )
        .await?
        else {
            return Ok(Value::Null);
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
            return Ok(Value::Null);
        };
        entries[i].1.clone()
    };
    ensure!(
        regex::Regex::new(r"^@(local|preview)/[A-Za-z0-9_-]+(:[0-9]+\.[0-9]+\.[0-9]+)?$")?
            .is_match(&spec),
        "Invalid template name"
    );
    let Some(dir) = select(false, true, cx).await?.into_iter().next() else {
        return Ok(Value::Null);
    };
    ensure!(
        dir.is_absolute() && std::fs::read_dir(&dir)?.next().is_none(),
        "Choose an empty folder. / 空のフォルダーを選択してください。"
    );
    Ok(json!({"spec":spec,"directory":dir}))
}

async fn export(mut data: Value, cx: &mut Cx) -> Result<Value> {
    let file = PathBuf::from(data["file"].as_str().context("Missing file")?);
    let ext = match data["output"]
        .as_str()
        .unwrap_or("")
        .trim_start_matches("tinymist.export")
    {
        "Pdf" => "pdf",
        "Text" => "txt",
        "Markdown" => "md",
        "TeX" => "tex",
        "Html" => "html",
        "Png" => "png",
        "Svg" => "svg",
        "Query" => "json",
        "Bundle" => "zip",
        _ => anyhow::bail!("Unknown export format"),
    };
    let Value::Array(rows) = data["rows"].take() else {
        anyhow::bail!("Missing results")
    };
    ensure!((1..=4096).contains(&rows.len()), "No export data");
    let multi = rows.len() > 1;
    let path = if multi {
        select(false, true, cx).await?.into_iter().next()
    } else {
        path_prompt(
            file.parent().context("Missing folder")?,
            &format!("export.{ext}"),
            cx,
        )
        .await?
    };
    let Some(path) = path else {
        return Ok(Value::Null);
    };
    let output = cx
        .background_spawn(async move {
            let dir = multi
                .then(|| tempfile::Builder::new().prefix("export-").tempdir_in(&path))
                .transpose()?;
            for (i, row) in rows.into_iter().enumerate() {
                let bytes = B64.decode(row["data"].as_str().context("Missing export data")?)?;
                let dest = dir.as_ref().map_or_else(
                    || path.clone(),
                    |d| d.path().join(format!("{:04}.{ext}", i + 1)),
                );
                writing_files::create(&dest, &[ext], &bytes)?;
            }
            anyhow::Ok(dir.map_or(path, |d| d.keep()))
        })
        .await?;
    cx.update(|_, cx| cx.reveal_path(&output))?;
    Ok(Value::Null)
}

pub(super) async fn show(
    mode: &str,
    data: Value,
    ws: &WeakEntity<Workspace>,
    cx: &mut Cx,
) -> Result<Value> {
    let edit = |value: String| json!({"start":data["start"],"end":data["end"],"text":value});
    match mode {
        "tm-export" => export(data, cx).await,
        "tm-font" | "tm-label" | "tm-symbol" => {
            let symbol = mode == "tm-symbol";
            let font = mode == "tm-font";
            let rows = data[if font { "families" } else { "rows" }]
                .as_array()
                .context("No results")?;
            let mut labels = Vec::new();
            let mut values = Vec::new();
            for row in rows {
                if symbol {
                    let (Some(id), Some(value)) = (
                        row["id"].as_str().filter(|s| s.starts_with("sym.")),
                        row["value"].as_str(),
                    ) else {
                        continue;
                    };
                    labels.push(format!(
                        "{value}    {id}    {}",
                        row["category"].as_str().unwrap_or("")
                    ));
                    values.push(vec![value.to_owned(), format!("#{id}"), id[4..].to_owned()]);
                } else if let Some(name) = row["name"].as_str() {
                    let name = name.trim_matches(['<', '>']);
                    if name.is_empty() {
                        continue;
                    }
                    labels.push(name.to_owned());
                    let after = data["text"]
                        .as_str()
                        .and_then(|s| s.get(..data["start"].as_u64()? as usize))
                        .is_some_and(|s| s.ends_with('@'));
                    values.push(vec![if font {
                        json!(name).to_string()
                    } else if after {
                        name.to_owned()
                    } else {
                        format!("@{name}")
                    }]);
                }
            }
            ensure!(!labels.is_empty(), "No results / 候補がありません。");
            let Some(i) = pick(
                t("Choose what to insert", "挿入する項目を選択"),
                labels,
                ws,
                cx,
            )
            .await?
            else {
                return Ok(Value::Null);
            };
            let mut options = values.swap_remove(i);
            let k = if symbol {
                let Some(k) = pick(t("Insert as", "挿入する形式"), options.clone(), ws, cx).await?
                else {
                    return Ok(Value::Null);
                };
                k
            } else {
                0
            };
            Ok(edit(options.swap_remove(k)))
        }
        "tm-insert" => {
            let folder = PathBuf::from(data["packageDir"].as_str().context("Missing folder")?);
            let path = PathBuf::from(data["output"].as_str().context("Missing entry")?);
            ensure!(
                preview_root::plain(&folder, &path) && path.extension().is_some_and(|x| x == "typ"),
                "Invalid template"
            );
            if pick(
                t(
                    "Insert only the source? Check relative paths.",
                    "本文だけ挿入します。相対パスを確認してください。",
                ),
                vec![path.display().to_string()],
                ws,
                cx,
            )
            .await?
            .is_none()
            {
                return Ok(Value::Null);
            }
            Ok(edit(
                cx.background_spawn(async move { writing_files::read(&path) })
                    .await?,
            ))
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
                .background_spawn(async move {
                    let mut files = vec![];
                    for pkg in std::fs::read_dir(&root)?
                        .take(4096)
                        .flatten()
                        .filter(|p| p.file_type().is_ok_and(|t| t.is_dir()))
                    {
                        for v in std::fs::read_dir(pkg.path())?.take(256).flatten() {
                            let path = v.path().join("lib.typ");
                            if preview_root::plain(&root, &path) && path.is_file() {
                                files.push(path)
                            }
                        }
                    }
                    anyhow::Ok(files)
                })
                .await?;
            ensure!(!items.is_empty(), "No local packages");
            let Some(i) = pick(
                t("Local packages", "ローカルパッケージ"),
                items.iter().map(|v| v.display().to_string()).collect(),
                ws,
                cx,
            )
            .await?
            else {
                return Ok(Value::Null);
            };
            Ok(json!({"open":items[i]}))
        }
        _ => anyhow::bail!("Unsupported Tinymist response"),
    }
}
