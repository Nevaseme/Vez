// SPDX-License-Identifier: GPL-3.0-or-later
//! Export destinations, project font directories and project-specific settings.
use super::*;

pub struct FolderPrompt(pub fn(String, &mut App) -> gpui::Task<Option<String>>);
impl gpui::Global for FolderPrompt {}

pub(super) fn folder_options(cx: &mut Context<SettingsWindow>) -> AnyElement {
    let mut rows = v_flex().gap_2().child(heading(tr(
        "After a manual export",
        "手動で書き出した後の動作",
    )));
    for (ext, value) in ["pdf", "png", "svg"].into_iter().zip(export_actions()) {
        let mut row = h_flex()
            .flex_wrap()
            .gap_1()
            .child(Label::new(ext.to_uppercase()));
        for (id, title) in [
            ("save", tr("Save only", "保存のみ")),
            ("vez", tr("Open in Vez", "Vez で開く")),
            ("system", tr("Default app", "既定のアプリ")),
            ("ask", tr("Ask", "毎回確認")),
        ] {
            if ext != "pdf" && id == "ask" {
                continue;
            }
            row = row.child(
                Button::new(format!("open-{ext}-{id}"), title)
                    .tooltip(move |_, cx| {
                        let detail = match id {
                            "save" => tr("Save the file without opening it.", "ファイルを保存します。保存後は開きません。"),
                            "vez" => tr("Open the exported file in Vez after saving.", "保存したファイルを Vez で開きます。"),
                            "system" => tr("Open the saved file in the default Windows app for this format.", "保存したファイルを、その形式に関連付けられた Windows のアプリで開きます。"),
                            _ => tr("Choose what to do after each PDF export.", "PDF を書き出すたびに、保存後の動作を選びます。"),
                        };
                        ui::Tooltip::with_meta(title, None, format!("{detail}\nvez.pdf.after_{ext}"), cx)
                    })
                    .toggle_state(value == id)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        update_vez(cx, move |data, parent| set_export(data, parent, ext, id));
                        cx.notify()
                    })),
            );
        }
        rows = rows.child(row);
    }
    let images = ui::vez_i18n::image_folder();
    rows.child(
        h_flex()
            .gap_2()
            .child(Label::new(tr("Pasted images", "画像の貼り付け先")))
            .child(
                Button::new(
                    "choose-image-dir",
                    if images.is_empty() {
                        tr("Same folder", "同じフォルダー").to_owned()
                    } else {
                        images.clone()
                    },
                )
                .tooltip(|_, cx| {
                    ui::Tooltip::with_meta(
                        tr("Where to save pasted images", "貼り付けた画像の保存先"),
                        None,
                        tr(
                            "Enter a folder such as figures/plots. Leave it blank to use the source folder or project root.\nvez.writing.image_folder",
                            "図/実験 などのサブフォルダーを指定します。空欄なら、原稿と同じフォルダーかプロジェクトの直下に保存します。\nvez.writing.image_folder",
                        ),
                        cx,
                    )
                })
                .on_click(cx.listener(move |_, _, _, cx| {
                    let Some(prompt) = cx.try_global::<FolderPrompt>().map(|p| p.0) else {
                        return;
                    };
                    let request = prompt(images.clone(), cx);
                    cx.spawn(async move |this, cx| {
                        if let Some(name) = request.await
                            && ui::vez_i18n::valid_folder(&name)
                        {
                            this.update(cx, |_, cx| {
                                update_vez(cx, move |data, parent| {
                                    let base = parent
                                        .writing
                                        .as_ref()
                                        .and_then(|w| w.image_folder.as_deref())
                                        .unwrap_or("");
                                    data.writing.get_or_insert_default().image_folder =
                                        (name != base).then_some(name);
                                });
                            })
                            .ok();
                        }
                    })
                    .detach();
                })),
            ),
    )
    .into_any_element()
}

pub(super) fn project_settings(
    file: crate::SettingsUiFile,
    scroll: &ScrollHandle,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let store = SettingsStore::global(cx);
    let options = store
        .get_content_for_file(file.to_settings())
        .and_then(|s| s.project.lsp.0.get("tinymist"))
        .and_then(|s| s.settings.as_ref());
    let global = store
        .merged_settings()
        .project
        .lsp
        .0
        .get("tinymist")
        .and_then(|s| s.settings.as_ref());
    let mut rows = v_flex()
        .id("vez-project")
        .size_full()
        .px_8()
        .py_4()
        .gap_2()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .child(
            Button::new(
                "vez-project-json",
                tr("Edit .zed/settings.json", ".zed/settings.json を編集"),
            )
            .tooltip(ui::Tooltip::text(tr(
                "Edit the settings file in this project. Changes override your user settings here.",
                "このプロジェクトの設定ファイルを開きます。ここで指定した項目はユーザー設定より優先されます。",
            )))
            .on_click(cx.listener(|page, _, win, cx| page.open_current_settings_file(win, cx))),
        )
        .child(Label::new(tr(
            "Tinymist settings for this project",
            "このプロジェクトの Tinymist 設定",
        )));
    if store.error_for_file(file.to_settings()).is_some()
        || options.is_some_and(|v| !v.is_object() && !v.is_null())
    {
        return rows
            .child(tr(
                "Fix the errors in .zed/settings.json before editing project settings.",
                "先に .zed/settings.json のエラーを修正してください。",
            ))
            .into_any_element();
    }
    for field in [
        "exportPdf",
        "outputPath",
        "fontPaths",
        "typstExtraArgs",
        "formatterMode",
        "lint",
        "completion",
        "inputs",
        "rootPath",
    ] {
        if let Some(setting) = options
            .and_then(|s| s.get(field))
            .or_else(|| global.and_then(|s| s.get(field)))
        {
            let source = if options.and_then(|s| s.get(field)).is_some() {
                tr("Project", "プロジェクト")
            } else {
                tr("User", "ユーザー")
            };
            let value = if field == "typstExtraArgs" {
                format!(
                    "{} {}",
                    setting.as_array().map_or(0, Vec::len),
                    tr("arguments", "件の引数")
                )
            } else if field == "inputs" {
                format!(
                    "{} {}",
                    setting.as_object().map_or(0, |v| v.len()),
                    tr("inputs", "件の入力値")
                )
            } else {
                setting.to_string()
            };
            rows = rows
                .child(Label::new(format!("{source} · {field} = {value}")).size(LabelSize::Small));
        }
    }
    let current = options.and_then(|s| s.get("fontPaths"));
    let saved = options.and_then(|s| s.get("vezDisabledFonts"));
    let paused = saved.is_some();
    let fonts = saved.or(current);
    if fonts.is_some_and(|v| {
        v.as_array()
            .is_none_or(|list| list.iter().any(|p| !p.is_string()))
    }) || paused && current.is_some()
    {
        rows = rows.child(tr(
            "Check fontPaths in .zed/settings.json.",
            ".zed/settings.json の fontPaths を確認してください。",
        ));
    } else {
        let list: Vec<String> = fonts
            .and_then(|s| s.as_array())
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        let target = file.clone();
        if !list.is_empty() {
            rows = rows.child(
                Button::new(
                    "toggle-project-fonts",
                    if paused {
                        tr("Enable project fonts", "プロジェクトのフォントを有効化")
                    } else {
                        tr("Disable project fonts", "プロジェクトのフォントを無効化")
                    },
                )
                .tooltip(ui::Tooltip::text(if paused {
                    tr("Search these folders for fonts again.", "これらのフォルダーからフォントを読み込む設定に戻します。")
                } else {
                    tr("Stop searching these folders. Vez keeps the list so you can enable them again.",
                       "フォントの検索を一時停止します。フォルダーの一覧は残るので、後から再開できます。")
                }))
                .on_click(move |_, win, cx| {
                    edit_project(target.clone(), win, cx, move |opts| {
                        let (from, to) = if paused {
                            ("vezDisabledFonts", "fontPaths")
                        } else {
                            ("fontPaths", "vezDisabledFonts")
                        };
                        if !opts.contains_key(to)
                            && let Some(v) = opts.remove(from)
                        {
                            opts.insert(to.into(), v);
                        }
                    });
                }),
            );
        }
        for (i, path) in list.into_iter().enumerate() {
            let target = file.clone();
            rows = rows.child(h_flex().gap_1().child(Label::new(path.clone())).child(
                Button::new(("remove-project-font", i), tr("Remove", "一覧から削除"))
                .tooltip(ui::Tooltip::text(tr(
                    "Remove this folder from the project’s search paths. The font files stay on disk.",
                    "このフォルダーを検索先から外します。フォントファイルは削除しません。",
                )))
                .on_click(
                    move |_, win, cx| {
                        let path = path.clone();
                        edit_project(target.clone(), win, cx, move |opts| {
                            let key = if paused {
                                "vezDisabledFonts"
                            } else {
                                "fontPaths"
                            };
                            if let Some(list) = opts.get_mut(key).and_then(|v| v.as_array_mut()) {
                                list.retain(|v| v.as_str() != Some(path.as_str()));
                                if list.is_empty() {
                                    opts.remove(key);
                                }
                            }
                        });
                    },
                ),
            ));
        }
        let target = file.clone();
        rows = rows.child(
            Button::new(
                "add-project-font",
                tr(
                    "Add project font folder",
                    "プロジェクトにフォントフォルダーを追加",
                ),
            )
            .tooltip(ui::Tooltip::text(tr(
                "Search an additional folder for fonts in this project only.",
                "このプロジェクトで使うフォントの検索先を追加します。",
            )))
            .disabled(paused)
            .on_click(cx.listener(move |_, _, win, cx| {
                let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: None,
                });
                let file = target.clone();
                cx.spawn_in(win, async move |_, cx| {
                    if let Ok(Ok(Some(paths))) = prompt.await
                        && let Some(path) = paths.first().and_then(|p| p.to_str())
                    {
                        let path = path.to_owned();
                        cx.update(|win, cx| {
                            edit_project(file, win, cx, move |opts| {
                                if opts.contains_key("vezDisabledFonts") {
                                    return;
                                }
                                let value =
                                    opts.entry("fontPaths").or_insert(serde_json::json!([]));
                                if let Some(list) = value.as_array_mut()
                                    && !list.iter().any(|v| v.as_str() == Some(&path))
                                {
                                    list.push(path.into());
                                }
                            })
                        })
                        .ok();
                    }
                })
                .detach();
            })),
        );
    }
    let initial = options
        .and_then(|s| s.get("outputPath"))
        .and_then(|v| v.as_str())
        .and_then(|v| v.strip_prefix("$root/")?.strip_suffix("/$name"))
        .unwrap_or_default()
        .to_owned();
    let invalid = options
        .and_then(|s| s.get("outputPath"))
        .is_some_and(|v| !v.is_string());
    if invalid {
        rows = rows.child(tr(
            "Check outputPath in .zed/settings.json.",
            ".zed/settings.json の outputPath を確認してください。",
        ));
    }
    let clear = file.clone();
    rows.child(
        Button::new(
            "project-output",
            tr("Set PDF export folder", "PDF の自動出力先を指定"),
        )
        .tooltip(ui::Tooltip::text(tr(
            "Enter a folder relative to the project root. Leave it blank to save PDFs in the root folder.",
            "プロジェクト内の保存先を指定します。空欄ならプロジェクトの直下に PDF を保存します。",
        )))
        .disabled(invalid)
        .on_click(cx.listener(move |_, _, win, cx| {
            let Some(prompt) = cx.try_global::<FolderPrompt>().map(|p| p.0) else {
                return;
            };
            let request = prompt(initial.clone(), cx);
            let file = file.clone();
            cx.spawn_in(win, async move |_, cx| {
                if let Some(name) = request.await
                    && ui::vez_i18n::valid_folder(&name)
                {
                    let path = if name.is_empty() {
                        "$root/$name".to_string()
                    } else {
                        format!("$root/{name}/$name")
                    };
                    cx.update(|win, cx| {
                        edit_project(file, win, cx, move |opts| {
                            opts.insert("outputPath".into(), path.into());
                        })
                    })
                    .ok();
                }
            })
            .detach();
        })),
    )
    .child(
        Button::new(
            "clear-project-output",
            tr("Use the folder from user settings", "ユーザー設定の出力先に戻す"),
        )
        .tooltip(ui::Tooltip::text(tr(
            "Remove this project’s export folder setting. Existing PDFs stay where they are.",
            "このプロジェクト専用の出力先を解除します。すでに保存した PDF は移動しません。",
        )))
        .disabled(invalid)
        .on_click(move |_, win, cx| {
            edit_project(clear.clone(), win, cx, |opts| {
                opts.remove("outputPath");
            })
        }),
    )
    .into_any_element()
}

fn edit_project(
    file: crate::SettingsUiFile,
    win: &mut Window,
    cx: &mut App,
    edit: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>) + Send + 'static,
) {
    if !matches!(file, crate::SettingsUiFile::Project(_)) {
        return;
    }
    if let Err(err) = crate::update_settings_file(file, None, win, cx, move |settings, _| {
        let server = settings.project.lsp.0.entry("tinymist".into()).or_default();
        let value = server.settings.get_or_insert_with(|| serde_json::json!({}));
        if let Some(opts) = value.as_object_mut() {
            edit(opts);
            if opts.is_empty() {
                server.settings = None;
            }
        }
        if *server == Default::default() {
            settings.project.lsp.0.remove("tinymist");
        }
    }) {
        eprintln!("Could not update project settings: {err}");
    }
}
