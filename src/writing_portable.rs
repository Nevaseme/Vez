// SPDX-License-Identifier: GPL-3.0-or-later
//! Explicit writing commands on macOS and Linux. Nothing runs on editor startup.
use super::writing_ui::{choose_file, citation_choices_in_editor as pick, writing_label as t};
use super::*;
use gpui::AsyncWindowContext as Cx;
use std::path::Path;
type Ws = WeakEntity<Workspace>;

pub(super) async fn path_prompt(dir: &Path, name: &str, cx: &mut Cx) -> Result<Option<PathBuf>> {
    Ok(cx
        .update(|_, cx| cx.prompt_for_new_path(dir, Some(name)))?
        .await??)
}
pub(super) async fn select(multiple: bool, folder: bool, cx: &mut Cx) -> Result<Vec<PathBuf>> {
    Ok(cx
        .update(|_, cx| {
            cx.prompt_for_paths(gpui::PathPromptOptions {
                files: !folder,
                directories: folder,
                multiple,
                prompt: None,
            })
        })?
        .await??
        .unwrap_or_default())
}
pub(super) async fn ask(label: &'static str, initial: &str, cx: &mut Cx) -> Result<Option<String>> {
    writing_picker::Input::Prompt(label)
        .ask(initial.to_owned(), cx)
        .await
}
fn field<'a>(input: &'a Value, key: &str) -> Result<&'a str> {
    input[key].as_str().context("Missing input")
}
async fn local(data: Value, cx: &mut Cx) -> Result<Value> {
    cx.background_spawn(async move {
        research::worker(
            include_str!("vez_research/writing.py").into(),
            "",
            "writing",
            "run",
            &data,
        )
        .await
    })
    .await
}

pub(super) async fn image(file: &Path, root: &Path, cx: &mut Cx) -> Result<String> {
    let Some(path) = choose_file(cx).await? else {
        return Ok(String::new());
    };
    ensure!(
        preview_root::plain(root, &path)
            && path.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(
                    e.to_ascii_lowercase().as_str(),
                    "png" | "jpg" | "jpeg" | "svg" | "gif" | "webp" | "pdf"
                )),
        "Choose an image in the project."
    );
    let name = if let Ok(rel) = path.strip_prefix(file.parent().context("Missing document folder")?)
    {
        rel.display().to_string()
    } else {
        format!("/{}", path.strip_prefix(root)?.display())
    };
    let Some(caption) = ask(
        t("Figure caption (optional)", "図のキャプション（任意）"),
        "",
        cx,
    )
    .await?
    else {
        return Ok(String::new());
    };
    let caption = if caption.is_empty() {
        String::new()
    } else {
        format!(", caption: {}", json!(caption))
    };
    Ok(format!(
        "#figure(image({}, width: 80%){caption})",
        json!(name)
    ))
}

async fn new_document(ws: &Ws, cx: &mut Cx) -> Result<Value> {
    let names = [
        "Blank",
        "実験レポート",
        "卒業論文",
        "Lab report",
        "Report",
        "Thesis",
        "Slides",
        t("From a .typ file", "既存の.typから"),
    ];
    let Some(i) = pick(
        t("New document", "新規作成"),
        names.iter().map(|x| x.to_string()).collect(),
        ws,
        cx,
    )
    .await?
    else {
        return Ok(Value::Null);
    };
    let content=match i{
        0=>String::new(),
        6=>"#set page(paper: \"presentation-16-9\", margin: 1cm)\n#set text(size: 26pt)\n= Title\n\n#pagebreak()\n= Results\n".into(),
        7=>{
            let Some(file)=choose_file(cx).await? else{return Ok(Value::Null)};
            ensure!(file.extension().is_some_and(|x|x=="typ"),"Choose a .typ file.");
            cx.background_spawn(async move{writing_files::read(&file)}).await?
        }
        _=>{
            let headings=match i{
                1=>"目的 原理 実験方法 結果 考察 結論",
                2=>"要旨 序論 研究手法 結果 考察 結論 謝辞",
                3=>"Objective Theory Method Results Discussion Conclusion",
                5=>"Abstract Introduction Methods Results Discussion Conclusion Acknowledgements",
                _=>"Introduction Results Conclusion"
            };
            let lang=if i<3{"ja"}else{"en"};
            format!("#set page(paper: \"a4\", numbering: \"1\")\n#set text(lang: \"{lang}\", size: 11pt)\n#set heading(numbering: \"1.1\")\n#align(center)[#text(size: 18pt, weight: \"bold\")[{}]]\n\n{}= {}\n",names[i],if i==2||i==5{"#outline()\n#pagebreak()\n"}else{""},headings.replace(' ',"\n\n= "))
        }
    };
    let home = PathBuf::from(std::env::var_os("HOME").context("Missing home directory")?);
    let Some(file) = path_prompt(&home, "main.typ", cx).await? else {
        return Ok(Value::Null);
    };
    cx.background_spawn(async move {
        writing_files::create(&file, &["typ"], content.as_bytes())?;
        Ok(json!({"open":file}))
    })
    .await
}

async fn review(mut input: Value, ws: &Ws, cx: &mut Cx) -> Result<Value> {
    let list = local(input.clone(), cx).await?;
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
            r["comment"].as_str().unwrap_or(""),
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
            return local(input, cx).await;
        }
    }
    let Some(author) = ask(
        t("Author", "投稿者"),
        row["author"].as_str().unwrap_or(""),
        cx,
    )
    .await?
    else {
        return Ok(Value::Null);
    };
    let Some(comment) = ask(
        t("Comment", "コメント"),
        row["comment"].as_str().unwrap_or(""),
        cx,
    )
    .await?
    else {
        return Ok(Value::Null);
    };
    input["comment"] = json!(comment);
    input["author"] = json!(author);
    if suggest {
        let Some(value) = ask(
            t("Replacement text", "置き換える文章"),
            row["replacement"].as_str().unwrap_or(""),
            cx,
        )
        .await?
        else {
            return Ok(Value::Null);
        };
        input["replacement"] = json!(value);
    }
    local(input, cx).await
}

async fn compile(mut cmd: smol::process::Command) -> Result<()> {
    cmd.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn()?;
    let pipe = child.stderr.take().context("Missing diagnostics")?;
    smol::future::or(
        async move {
            let log = compiler::read_limited(pipe, 2 << 20).await?;
            ensure!(
                child.status().await?.success(),
                "Compilation failed. {}",
                String::from_utf8_lossy(&log)
                    .chars()
                    .take(1200)
                    .collect::<String>()
            );
            Ok(())
        },
        async {
            smol::Timer::after(Duration::from_secs(120)).await;
            anyhow::bail!("Compilation timed out")
        },
    )
    .await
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
        return local(
            json!({"mode":"zip","files":files,"root":root,"dest":dest}),
            cx,
        )
        .await;
    }
    ensure!(
        file.extension().is_some_and(|e| e == "typ") && preview_root::plain(&root, &file),
        "Select a local Typst document."
    );
    let Some(parent) = select(false, true, cx).await?.into_iter().next() else {
        return Ok(Value::Null);
    };
    let ext = ["png", "svg"][i];
    let binary = preview_platform::tinymist()?;
    let target = cx
        .background_spawn(async move {
            let stage = tempfile::Builder::new()
                .prefix("pages-")
                .tempdir_in(parent)?;
            let mut cmd = compiler::command(&binary);
            cmd.arg("compile");
            compiler::options(&mut cmd, &root, &input["compiler"])?;
            cmd.arg("--root")
                .arg(&root)
                .arg(&file)
                .arg(stage.path().join(format!("page-{{0p}}.{ext}")))
                .current_dir("/");
            compile(cmd).await?;
            ensure!(
                std::fs::read_dir(stage.path())?.next().is_some(),
                "No pages exported"
            );
            anyhow::Ok(stage.keep())
        })
        .await?;
    cx.update(|_, cx| cx.reveal_path(&target))?;
    Ok(Value::Null)
}

async fn external(file: PathBuf, ws: &Ws, cx: &mut Cx) -> Result<Value> {
    let quarto = file.extension().is_some_and(|x| x == "qmd");
    ensure!(
        quarto || file.extension().is_some_and(|x| x == "tex"),
        "Choose a .tex or .qmd file."
    );
    let bins = if quarto {
        &["quarto"][..]
    } else {
        &["lualatex", "xelatex", "pdflatex"][..]
    };
    let candidates: Vec<_> = bins
        .iter()
        .flat_map(|name| {
            [
                "/usr/bin",
                "/usr/local/bin",
                "/opt/homebrew/bin",
                "/Library/TeX/texbin",
                "/Applications/quarto/bin",
            ]
            .into_iter()
            .map(move |dir| Path::new(dir).join(name))
        })
        .filter(|p| p.is_file())
        .collect();
    ensure!(
        !candidates.is_empty(),
        "Install Quarto or a LaTeX distribution first."
    );
    let Some(i) = pick(
        t(
            "Run only if you trust this project",
            "信頼できるプロジェクトでのみ実行してください",
        ),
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
    cx.background_spawn(compile(cmd)).await?;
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
    if mode == "new" {
        return new_document(ws, cx).await;
    }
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
            let names = ["en_US", "en_GB", "fr_FR", "de_DE", "es_ES", "it_IT"];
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
                    .is_some_and(|x| x == "md" || x == "markdown"),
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
                        note.extension()
                            .is_some_and(|x| x == "md" || x == "markdown")
                            && preview_root::plain(&root, &note),
                        "Choose a note in this project."
                    );
                    let source = file.parent().context("Missing folder")?;
                    let base = source
                        .ancestors()
                        .find(|p| note.starts_with(p))
                        .context("Missing project")?;
                    let rel = "../".repeat(source.strip_prefix(base)?.components().count())
                        + note.strip_prefix(base)?.to_str().context("Invalid path")?;
                    ensure!(
                        !rel.contains(['[', ']', '\n', '|', '#']),
                        "Unsupported note name"
                    );
                    data["wrap"] = json!(["[[", format!("{rel}]]")]);
                }
                return local(data, cx).await;
            }
        }
        "math" => return local(data, cx).await,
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
