// SPDX-License-Identifier: GPL-3.0-or-later
//! Editor-native writing commands on all three platforms. Nothing runs on editor startup.
use super::writing_ui::{choose_file, citation_choices_in_editor as pick, writing_label as t};
use super::*;
use gpui::AsyncWindowContext as Cx;
use std::path::Path;
type Ws = WeakEntity<Workspace>;

use super::writing_form::{Field, prompt};
use super::writing_picker::{path_prompt, select};
fn field<'a>(input: &'a Value, key: &str) -> Result<&'a str> {
    input[key].as_str().context("Missing input")
}
async fn local(mut data: Value, cx: &mut Cx) -> Result<Value> {
    cx.background_spawn(async move {
        match field(&data, "mode")? {
            "fix" => Ok(data["suggestions"].take()),
            "links" => writing_sources::links(
                Path::new(field(&data, "root")?),
                Path::new(field(&data, "file")?),
                field(&data, "text")?,
                data["japanese"] == true,
            ),
            "notes" => Ok(json!({"start":data["start"],"end":data["end"],
                "text":format!("{}{}{}",data["wrap"][0].as_str().unwrap_or(""),
                       field(&data,"text")?,data["wrap"][1].as_str().unwrap_or(""))})),
            "review" => writing_review::inspect(&data),
            "spell" => {
                writing_spell::check(
                    field(&data, "text")?,
                    usize::try_from(data["start"].as_u64().context("No selection")?)?,
                    field(&data, "language")?,
                )
                .await
            }
            _ => anyhow::bail!("Invalid writing command"),
        }
    })
    .await
}

async fn review(mut input: Value, ws: &Ws, cx: &mut Cx) -> Result<Value> {
    let list = local(
        json!({"mode":"review","root":input["root"],"file":input["file"]}),
        cx,
    )
    .await?;
    input["version"] = list["version"].clone();
    let rows = list["rows"].as_array().context("Invalid review")?;
    let mut labels = vec![
        t("Comment on selection", "選択した箇所にコメント").to_owned(),
        t("Suggest a replacement", "選択した箇所の修正を提案").to_owned(),
    ];
    labels.extend(rows.iter().map(|r| {
        format!(
            "{}   {}   {}",
            r["author"].as_str().unwrap_or(""),
            r["comment"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(100)
                .collect::<String>()
                .replace(['\n', '\r'], " "),
            r["quote"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(80)
                .collect::<String>()
        )
    }));
    let Some(i) = pick(
        t("Comments and suggestions", "コメントと修正案"),
        labels,
        ws,
        cx,
    )
    .await?
    else {
        return Ok(Value::Null);
    };
    let mut row = &Value::Null;
    let mut suggest = i == 1;
    input["action"] = json!("add");
    if i >= 2 {
        row = &rows[i - 2];
        suggest = row["replacement"].is_string();
        input["index"] = json!(i - 2);
        let mut choices = vec![t("Edit", "編集").to_owned(), t("Delete", "削除").to_owned()];
        if let Some(text) = row["replacement"].as_str() {
            choices.push(format!("{}   {text}", t("Accept", "修正を反映")))
        }
        let Some(k) = pick(t("Review", "レビュー"), choices, ws, cx).await? else {
            return Ok(Value::Null);
        };
        input["action"] = json!(["edit", "remove", "apply"][k]);
        if k > 0 {
            let mut fields = vec![Field::preview(
                t("Selected text", "選択した文章"),
                field(row, "quote")?,
            )];
            if let Some(comment) = row["comment"].as_str().filter(|s| !s.is_empty()) {
                fields.push(Field::preview(t("Comment", "コメント"), comment));
            }
            if let Some(text) = row["replacement"].as_str() {
                fields.push(Field::preview(
                    t("Replacement text", "置き換える文章"),
                    text,
                ));
            }
            let action = if k == 1 {
                t("Delete comment", "コメントを削除")
            } else {
                t("Apply to editor", "原稿に反映")
            };
            if prompt(t("Review", "レビュー"), action, fields, ws, cx)
                .await?
                .is_none()
            {
                return Ok(Value::Null);
            }
            return local(input, cx).await;
        }
    }
    let quote = if i >= 2 {
        field(row, "quote")?
    } else {
        let start = input["start"].as_u64().context("Missing selection")? as usize;
        let end = input["end"].as_u64().context("Missing selection")? as usize;
        field(&input, "text")?
            .get(start..end)
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 65535)
            .context(t("Select a short passage.", "短い文章を選択してください。"))?
    };
    let mut fields = vec![
        Field::preview(t("Selected text", "選択した文章"), quote),
        Field::line(t("Author", "投稿者"), row["author"].as_str().unwrap_or("")),
        Field::paragraph(
            t("Comment", "コメント"),
            row["comment"].as_str().unwrap_or(""),
        ),
    ];
    if suggest {
        fields.push(Field::paragraph(
            t("Replacement text", "置き換える文章"),
            row["replacement"].as_str().unwrap_or(quote),
        ));
    }
    let Some(values) = prompt(t("Review", "レビュー"), t("Save", "保存"), fields, ws, cx).await?
    else {
        return Ok(Value::Null);
    };
    input["author"] = json!(values[0]);
    input["comment"] = json!(values[1]);
    input["replacement"] = json!(values.get(2));
    local(input, cx).await
}

async fn export(input: Value, file: PathBuf, root: PathBuf, ws: &Ws, cx: &mut Cx) -> Result<Value> {
    let Some(i) = pick(
        t("Export", "書き出す"),
        vec![
            "PNG".into(),
            "SVG".into(),
            t("ZIP of selected files", "選択したファイルをZIPに保存").into(),
        ],
        ws,
        cx,
    )
    .await?
    else {
        return Ok(Value::Null);
    };
    if i == 2 {
        let files = select(true, false, cx).await?;
        if files.is_empty() {
            return Ok(Value::Null);
        }
        let Some(dest) = path_prompt(&root, "sources.zip", cx).await? else {
            return Ok(Value::Null);
        };
        cx.background_spawn(async move { writing_sources::archive(&root, &files, &dest) })
            .await?;
        return Ok(Value::Null);
    }
    ensure!(
        file.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("typ"))
            && preview_root::plain(&root, &file),
        "Select a local Typst document."
    );
    let Some(parent) = select(false, true, cx).await?.into_iter().next() else {
        return Ok(Value::Null);
    };
    let ext = ["png", "svg"][i];
    let binary = preview_platform::tinymist()?;
    let target = cx
        .background_spawn(async move {
            writing_export::pages(&binary, &root, &file, &input["compiler"], &parent, ext).await
        })
        .await?;
    cx.update(|_, cx| cx.reveal_path(&target))?;
    Ok(Value::Null)
}

async fn external(file: PathBuf, ws: &Ws, cx: &mut Cx) -> Result<Value> {
    let quarto = file
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("qmd"));
    ensure!(
        quarto
            || file
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("tex")),
        "Choose a .tex or .qmd file."
    );
    let bins = if quarto {
        &["quarto"][..]
    } else {
        &["lualatex", "xelatex", "pdflatex"][..]
    };
    #[cfg(unix)]
    let dirs = [
        "/usr/bin",
        "/usr/local/bin",
        "/opt/homebrew/bin",
        "/Library/TeX/texbin",
        "/Applications/quarto/bin",
    ]
    .map(PathBuf::from);
    #[cfg(windows)]
    let dirs = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|p| {
            p.is_absolute()
                && matches!(p.components().next(),Some(std::path::Component::Prefix(t))
        if matches!(t.kind(),std::path::Prefix::Disk(_)))
        })
        .collect::<Vec<_>>();
    let mut candidates = cx
        .background_spawn(async move {
            bins.iter()
                .flat_map(|name| {
                    dirs.iter()
                        .map(move |dir| dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
                })
                .filter(|p| p.is_file())
                .collect::<Vec<_>>()
        })
        .await;
    if candidates.is_empty() {
        let Some(manual) = choose_file(cx).await? else {
            return Ok(Value::Null);
        };
        ensure!(
            manual.is_absolute()
                && manual.file_name().is_some_and(|s| bins
                    .iter()
                    .any(|name| s.eq_ignore_ascii_case(
                        format!("{name}{}", std::env::consts::EXE_SUFFIX).as_str()
                    ))),
            "Select the Quarto or LaTeX executable."
        );
        candidates.push(manual);
    }
    let Some(i) = pick(
        if quarto {
            t(
                "Quarto may run code and project hooks. Run only trusted projects.",
                "Quarto はコードやフックを実行できます。信頼するプロジェクトのみ実行してください。",
            )
        } else {
            t(
                "Choose a LaTeX engine for this trusted document",
                "信頼できる原稿の LaTeX エンジンを選択",
            )
        },
        candidates.iter().map(|v| v.display().to_string()).collect(),
        ws,
        cx,
    )
    .await?
    else {
        return Ok(Value::Null);
    };
    let dir = tempfile::tempdir()?;
    let mut cmd = compiler::command(&candidates[i]);
    cmd.current_dir(file.parent().context("Missing folder")?);
    if quarto {
        cmd.arg("render")
            .arg(&file)
            .args(["--to", "pdf", "--output", "preview.pdf", "--output-dir"])
            .arg(dir.path());
    } else {
        cmd.args([
            "-no-shell-escape",
            "-interaction=nonstopmode",
            "-halt-on-error",
            "-jobname=preview",
        ])
        .arg(format!("-output-directory={}", dir.path().display()))
        .arg(file);
    }
    cx.background_spawn(writing_export::compile(cmd)).await?;
    let path = dir.path().join("preview.pdf");
    ensure!(
        path.is_file() && !path.is_symlink(),
        "Check the project's PDF output settings."
    );
    ws.update_in(cx, |ws, win, cx| {
        ReadingTab::temporary(ws, path, dir, win, cx)
    })?;
    Ok(Value::Null)
}

pub(super) async fn show(
    mode: &'static str,
    mut data: Value,
    ws: &Ws,
    cx: &mut Cx,
) -> Result<Value> {
    let root = PathBuf::from(field(&data, "root")?);
    let file = PathBuf::from(field(&data, "file")?);
    data["mode"] = json!(mode);
    if matches!(mode, "export" | "external" | "present") {
        ensure!(
            data["dirty"] == false
                && data["dirtyFiles"]
                    .as_array()
                    .is_none_or(|items| items.is_empty()),
            "{}",
            t(
                "Save the project files first.",
                "先にプロジェクトのファイルを保存してください。"
            )
        );
        if mode == "external" {
            return external(file, ws, cx).await;
        }
        let file = data["main"].as_str().map(PathBuf::from).unwrap_or(file);
        if mode == "export" {
            return export(data, file, root, ws, cx).await;
        }
        let binary = preview_platform::tinymist()?;
        let output = cx
            .background_spawn(async move {
                saved_preview::pdf(&binary, &root, &file, &data["compiler"]).await
            })
            .await?;
        ws.update_in(cx, |ws, win, cx| {
            ReadingTab::temporary(ws, output.path.clone(), output, win, cx)
        })?;
        return Ok(Value::Null);
    }
    match mode {
        "review" => return review(data, ws, cx).await,
        "spell" => {
            let names = writing_spell::LANGUAGES;
            let Some(i) = pick(
                t("Spelling language", "スペルチェックの言語"),
                names.iter().map(|s| s.to_string()).collect(),
                ws,
                cx,
            )
            .await?
            else {
                return Ok(Value::Null);
            };
            data["language"] = json!(names[i]);
        }
        "notes" | "links" => {
            ensure!(
                file.extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| matches!(
                        x.to_ascii_lowercase().as_str(),
                        "md" | "markdown" | "mdx" | "mdc" | "mdwn"
                    )),
                "Open a Markdown document."
            );
            if mode == "notes" {
                let labels = [
                    t("Heading", "見出し"),
                    t("Bold", "太字"),
                    t("Italic", "斜体"),
                    t("Code", "コード"),
                    t("Link to a note", "ノートへのリンク"),
                ];
                let Some(i) = pick(
                    t("Format selection", "選択範囲の書式"),
                    labels.iter().map(|s| s.to_string()).collect(),
                    ws,
                    cx,
                )
                .await?
                else {
                    return Ok(Value::Null);
                };
                data["wrap"] = json!(
                    [
                        ("## ", ""),
                        ("**", "**"),
                        ("*", "*"),
                        ("\x60", "\x60"),
                        ("[[", "]]")
                    ][i]
                );
                if i == 4 && data["start"] == data["end"] {
                    let Some(note) = choose_file(cx).await? else {
                        return Ok(Value::Null);
                    };
                    ensure!(
                        writing_sources::note(&note) && preview_root::plain(&root, &note),
                        "Choose a note in this project."
                    );
                    let source = file.parent().context("Missing folder")?;
                    let base = source
                        .ancestors()
                        .find(|p| note.starts_with(p))
                        .context("Missing project")?;
                    let rel = "../".repeat(source.strip_prefix(base)?.components().count())
                        + &note
                            .strip_prefix(base)?
                            .to_str()
                            .context("Invalid path")?
                            .replace('\\', "/");
                    ensure!(
                        !rel.contains(['[', ']', '\n', '|', '#']),
                        "Unsupported note name"
                    );
                    data["wrap"] = json!(["[[", format!("{rel}]]")]);
                }
                return local(data, cx).await;
            }
        }
        "math" => {
            let preview = Field::preview("Typst", field(&data, "text")?);
            if prompt(
                t("Convert LaTeX math", "LaTeX 数式を変換"),
                t("Replace selection", "選択範囲を置き換える"),
                vec![preview],
                ws,
                cx,
            )
            .await?
            .is_some()
            {
                return Ok(data);
            }
            return Ok(Value::Null);
        }
        "fix" => (),
        _ => anyhow::bail!("Unknown writing command: {mode}"),
    }
    let result = local(data, cx).await?;
    let rows = result.as_array().context("Missing results")?;
    if rows.is_empty() {
        let label = if mode == "links" {
            t(
                "No links or backlinks found.",
                "リンクや参照元がありません。",
            )
        } else {
            t("No suggestions found.", "修正候補はありません。")
        };
        cx.update(|win, cx| win.prompt(gpui::PromptLevel::Info, label, None, &["OK"], cx))?
            .await
            .ok();
        return Ok(Value::Null);
    }
    let title = if mode == "links" {
        t("Links and backlinks", "リンクと参照元")
    } else {
        t("Choose a correction", "修正候補を選択")
    };
    let labels = rows
        .iter()
        .map(|r| r["label"].as_str().unwrap_or("").to_owned())
        .collect();
    Ok(pick(title, labels, ws, cx)
        .await?
        .map(|i| rows[i].clone())
        .unwrap_or(Value::Null))
}
