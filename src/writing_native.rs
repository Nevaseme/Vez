// SPDX-License-Identifier: GPL-3.0-or-later
//! Small editor-native dialogs shared by all hosts.
use super::writing_picker::{ask, path_prompt};
use super::writing_ui::{choose_file, citation_choices_in_editor as pick, writing_label as t};
use super::*;
use gpui::AsyncWindowContext as Cx;
use std::borrow::Cow;
use std::path::Path;

pub(super) async fn new_document(ws: &WeakEntity<Workspace>, cx: &mut Cx) -> Result<Value> {
    let mut names: Vec<_> = writing_assets::TEMPLATES
        .iter()
        .map(|s| s.to_string())
        .collect();
    names.push(t("From a .typ file", "既存の .typ から").into());
    let Some(i) = pick(t("New document", "新規作成"), names, ws, cx).await? else {
        return Ok(Value::Null);
    };
    let (content, assets) = if let Some(kind) = writing_assets::TEMPLATES.get(i) {
        (
            writing_assets::template(kind)?,
            !matches!(*kind, "Blank" | "Slides"),
        )
    } else {
        let Some(file) = choose_file(cx).await? else {
            return Ok(Value::Null);
        };
        ensure!(
            file.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("typ")),
            "Choose a .typ file."
        );
        (
            cx.background_spawn(async move { writing_files::read(&file) })
                .await?,
            false,
        )
    };
    let home = std::env::home_dir().context("Missing home directory")?;
    let Some(file) = path_prompt(&home, "main.typ", cx).await? else {
        return Ok(Value::Null);
    };
    cx.background_spawn(async move {
        writing_assets::create_document(&file, &content, assets)?;
        Ok(json!({"open":file}))
    })
    .await
}

pub(super) async fn image(
    file: &Path,
    root: &Path,
    ws: &WeakEntity<Workspace>,
    cx: &mut Cx,
) -> Result<String> {
    let Some(choice) = pick(
        t("Insert image", "画像を挿入"),
        vec![
            t("Use an image in the project", "プロジェクト内の画像を使う").into(),
            t("Optimize a copy…", "複製を最適化…").into(),
        ],
        ws,
        cx,
    )
    .await?
    else {
        return Ok(String::new());
    };
    let Some(image) = choose_file(cx).await? else {
        return Ok(String::new());
    };
    let (root, file) = (root.to_owned(), file.to_owned());
    if choice == 1 {
        return optimize_image(image, file, root, ws, cx).await;
    }
    let name = cx
        .background_spawn(async move { writing_assets::image_path(&root, &file, &image) })
        .await?;
    let Some(caption) = ask(
        t("Figure caption (optional)", "図のキャプション（任意）"),
        "",
        cx,
    )
    .await?
    else {
        return Ok(String::new());
    };
    writing_assets::figure(&name, &caption, "", 80)
}

async fn optimize_image(
    path: PathBuf,
    file: PathBuf,
    root: PathBuf,
    ws: &WeakEntity<Workspace>,
    cx: &mut Cx,
) -> Result<String> {
    use writing_picker::{Picture, preview};
    let photo = cx
        .background_spawn(async move { writing_image::Photo::open(&path) })
        .await?;
    let mut width = photo.width().min(1600);
    let mut jpeg = photo.jpeg;
    let mut quality = 85u8;
    let photo = Arc::new(photo);
    loop {
        let source = photo.clone();
        let copy = cx
            .background_spawn(async move { source.convert(width, jpeg.then_some(quality)) })
            .await?;
        let ext = if jpeg { "jpg" } else { "png" };
        let mut actions = vec![
            format!(
                "{}   {} B → {} B",
                t("Insert copy", "複製を挿入"),
                photo.size,
                copy.bytes.len()
            ),
            t("Save a copy as…", "複製を別名で保存…").into(),
            format!("{}   {} × {} px", t("Width", "幅"), width, copy.height),
            if jpeg {
                t("JPEG → PNG", "JPEG → PNG")
            } else {
                t("PNG → JPEG (white background)", "PNG → JPEG（白背景）")
            }
            .into(),
        ];
        if jpeg {
            actions.push(format!("{}   {}", t("JPEG quality", "JPEG 品質"), quality));
        }
        let action = preview(
            t(
                "Original (left) and copy (right)",
                "元画像（左）と複製（右）",
            ),
            actions,
            Some(Picture::new(copy.preview)),
            ws,
            cx,
        )
        .await?;
        match action {
            Some(0) => {
                let folder = ui::vez_i18n::image_folder();
                let top = ui::vez_i18n::option("paste-project");
                return cx
                    .background_spawn(async move {
                        let base = if top {
                            root.as_path()
                        } else {
                            file.parent().context("Missing image folder")?
                        };
                        ensure!(preview_root::plain(&root, base), "Invalid project folder.");
                        writing_assets::store_image(base, &folder, top, copy.bytes, ext, None)
                    })
                    .await;
            }
            Some(1) => {
                let Some(dest) = path_prompt(
                    file.parent().context("Missing folder")?,
                    &format!("image.{ext}"),
                    cx,
                )
                .await?
                else {
                    continue;
                };
                cx.background_spawn(async move {
                    writing_files::create(
                        &dest,
                        if jpeg { &["jpg", "jpeg"] } else { &["png"] },
                        &copy.bytes,
                    )
                })
                .await?;
                return Ok(String::new());
            }
            Some(2) => {
                if let Some(value) = ask(
                    t(
                        "Width in pixels (up to original width)",
                        "幅をピクセルで指定（元画像の幅まで）",
                    ),
                    &width.to_string(),
                    cx,
                )
                .await?
                {
                    width = value.trim().parse()?;
                }
            }
            Some(3) => jpeg = !jpeg,
            Some(4) => {
                if let Some(value) = ask(
                    t("JPEG quality (1–100)", "JPEG 品質（1～100）"),
                    &quality.to_string(),
                    cx,
                )
                .await?
                {
                    quality = value.trim().parse()?;
                }
            }
            _ => return Ok(String::new()),
        }
    }
}

pub(super) fn paste(
    editor: &mut Editor,
    image: &gpui::Image,
    win: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    if !ui::vez_i18n::option("paste") {
        return false;
    }
    start(editor, Cow::Borrowed(image), false, win, cx).is_some()
}

pub(super) fn paste_figure(
    editor: &mut Editor,
    image: gpui::Image,
    win: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    start(editor, Cow::Owned(image), true, win, cx).is_some()
}

fn start(
    editor: &mut Editor,
    image: Cow<'_, gpui::Image>,
    figure: bool,
    win: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<()> {
    let buffer = editor.buffer().read(cx).as_singleton()?;
    let path = path_of(&buffer, cx)?;
    let project = editor.project()?.read(cx);
    if !project.is_local() || editor.read_only(cx) || buffer.read(cx).has_conflict() {
        return None;
    }
    let tree = project.worktree_for_id(buffer.read(cx).file()?.worktree_id(cx), cx)?;
    let tree = tree.read(cx);
    let top = !tree.is_single_file() && ui::vez_i18n::option("paste-project");
    let base = if top {
        tree.abs_path().to_path_buf()
    } else {
        path.parent()?.to_owned()
    };
    let folder = ui::vez_i18n::image_folder();
    let version = buffer.read(cx).version();
    let selection = editor.selections.newest_anchor().clone();
    let ext = image.format.extension();
    if image.bytes.len() > 64 << 20 || editor.selections.count() != 1 {
        let _ = win.prompt(
            gpui::PromptLevel::Warning,
            t(
                "Use one cursor and an image up to 64 MiB.",
                "カーソルは1つ、画像は64 MiB以内にしてください。",
            ),
            None,
            &["OK"],
            cx,
        );
        return Some(());
    }
    // PasteFigure already owns the clipboard image. Transfer that allocation
    // to the background task, and clone only on Zed's borrowed Paste path.
    let bytes = match image {
        Cow::Owned(image) => image.bytes,
        Cow::Borrowed(image) => image.bytes.clone(),
    };
    cx.spawn_in(win, async move |owner, cx| {
        let result: Result<()> = async {
            let current = |ed: &Editor, cx: &App| {
                ed.buffer().read(cx).as_singleton().as_ref() == Some(&buffer)
                    && path_of(&buffer, cx).as_ref() == Some(&path)
                    && buffer.read(cx).version() == version
                    && !buffer.read(cx).has_conflict()
                    && !ed.read_only(cx)
                    && ed.selections.count() == 1
                    && ed.selections.newest_anchor() == &selection
            };
            let description = if figure {
                let Some(caption) = ask(t("Figure caption", "図のキャプション"), "", cx).await?
                else {
                    return Ok(());
                };
                let default = chrono::Local::now().format("fig-%Y%m%d-%H%M%S").to_string();
                let Some(label) = ask(
                    t("Figure label (optional)", "図のラベル（任意）"),
                    &default,
                    cx,
                )
                .await?
                else {
                    return Ok(());
                };
                ensure!(
                    owner.update(cx, |ed, cx| current(ed, cx))?,
                    "{}",
                    t(
                        "Source or selection changed.",
                        "原稿または選択範囲が変わりました。"
                    )
                );
                Some((caption, label))
            } else {
                None
            };
            let code = cx
                .background_spawn(async move {
                    writing_assets::store_image(
                        &base,
                        &folder,
                        top,
                        bytes,
                        ext,
                        description.as_ref().map(|(c, l)| (c.as_str(), l.as_str())),
                    )
                })
                .await?;
            owner.update_in(cx, |ed, win, cx| {
                if current(ed, cx) {
                    ed.insert(&code, win, cx);
                } else {
                    // Do not overwrite a clipboard the user may already have replaced.
                    let _ = win.prompt(
                        gpui::PromptLevel::Warning,
                        t(
                            "Image saved. The selection changed before insertion.",
                            "画像を保存しました。選択範囲が変わったため挿入を中止しました。",
                        ),
                        Some(&code),
                        &["OK"],
                        cx,
                    );
                }
            })?;
            Ok(())
        }
        .await;
        if let Err(e) = result {
            let _ = cx.update(|win, cx| {
                let _ = win.prompt(
                    gpui::PromptLevel::Warning,
                    t("Could not paste the image", "画像を貼り付けられません"),
                    Some(&e.to_string()),
                    &["OK"],
                    cx,
                );
            });
        }
    })
    .detach();
    Some(())
}
