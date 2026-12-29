// SPDX-License-Identifier: GPL-3.0-or-later
use crate::SettingsWindow;
use gpui::ReadGlobal as _;
use gpui::{ScrollHandle, prelude::*};
use settings::SettingsStore;
use ui::{Checkbox, ToggleState, prelude::*};

#[path = "preview_options.rs"]
mod preview_options;
use preview_options::Feature;

#[derive(Clone, Copy)]
pub struct Features {
    pub japanese_ui: bool,
    pub dark_preview: bool,
    pub edit_pdf: bool,
    pub draft: bool,
    pub low_ram: bool,
    pub follow: bool,
    pub click_only: bool,
    pub cursor_ring: bool,
    pub save_only: bool,
    pub partial: bool,

    pub pdf_window: bool,
}
impl gpui::Global for Features {}

pub struct Installation(pub fn(&mut App) -> AnyElement);
impl gpui::Global for Installation {}

fn directory() -> Option<std::path::PathBuf> {
    Some(
        std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("ZedTypst")
            .join("features"),
    )
}

impl Features {
    pub fn pdf_in_window(self, alternate: bool) -> bool {
        preview_options::pdf_in_window(self.pdf_window, alternate)
    }
    pub fn load() -> Self {
        let dir = directory();
        ui::vez_i18n::load_options(dir.as_deref(), Feature::Statistics.enabled(dir.as_deref()));
        Self {
            japanese_ui: Feature::JapaneseUi.enabled(dir.as_deref()),
            dark_preview: Feature::DarkPreview.enabled(dir.as_deref()),
            edit_pdf: Feature::EditPdf.enabled(dir.as_deref()),
            draft: Feature::Draft.enabled(dir.as_deref()),
            low_ram: Feature::LowRam.enabled(dir.as_deref()),
            follow: Feature::Follow.enabled(dir.as_deref()),
            click_only: Feature::ClickOnly.enabled(dir.as_deref()),
            cursor_ring: Feature::CursorRing.enabled(dir.as_deref()),
            save_only: Feature::SaveOnly.enabled(dir.as_deref()),
            partial: Feature::Partial.enabled(dir.as_deref()),

            pdf_window: Feature::PdfWindow.enabled(dir.as_deref()),
        }
    }
}

#[path = "pdf_export.rs"]
mod pdf_export;

fn export_choices(
    key: &'static str,
    selected: &str,
    choices: &[(&'static str, &'static str, &'static str)],
    disabled: bool,
) -> AnyElement {
    let buttons = choices
        .iter()
        .map(|&(id, value, title)| {
            Button::new(id, title)
                .toggle_state(selected == value)
                .disabled(disabled)
                .on_click(move |_, _, cx| {
                    SettingsStore::global(cx).update_settings_file(
                        <dyn fs::Fs>::global(cx),
                        move |settings, _| {
                            let server =
                                settings.project.lsp.0.entry("tinymist".into()).or_default();
                            pdf_export::set_option(&mut server.settings, key, value);
                        },
                    );
                })
        })
        .collect::<Vec<_>>();
    h_flex()
        .flex_wrap()
        .gap_1()
        .children(buttons)
        .into_any_element()
}

fn export_settings(cx: &App) -> AnyElement {
    let store = SettingsStore::global(cx);
    let options = store
        .merged_settings()
        .project
        .lsp
        .0
        .get("tinymist")
        .and_then(|server| server.settings.as_ref());
    let disabled = options.is_some_and(|s| !s.is_null() && !s.is_object());
    let trigger = pdf_export::trigger(options);
    let output = options
        .and_then(|s| s.get("outputPath")?.as_str())
        .filter(|path| !path.is_empty())
        .unwrap_or(pdf_export::BESIDE);
    let hint = if disabled {
        tr(
            "Check lsp.tinymist.settings in settings.json.",
            "settings.json の lsp.tinymist.settings を確認してください。",
        )
    } else if trigger == "onType" {
        tr(
            "Tinymist writes a PDF as you type. This can slow down large documents.",
            "入力中もPDFを更新します。長い原稿では処理が重くなることがあります。",
        )
    } else if trigger == "onDocumentHasTitle" {
        tr(
            "Automatically export documents with a title.",
            "タイトルを指定した原稿を自動出力します。",
        )
    } else if trigger == "onSave" {
        tr(
            "Write a PDF whenever a Typst file is saved, including auto-save.",
            "Ctrl+S または自動保存でTypst原稿を保存すると、PDFを書き出します。",
        )
    } else {
        tr(
            "Choose when Tinymist writes a PDF. Low RAM mode pauses automatic export.",
            "TinymistがPDFを書き出すタイミングを選びます。省メモリモード中は自動出力が停止します。",
        )
    };
    v_flex()
        .gap_2()
        .child(Label::new(tr("PDF export", "PDFの出力")))
        .child(export_choices(
            "exportPdf",
            trigger,
            &[
                ("pdf-manual", "never", tr("Manual", "手動")),
                (
                    "pdf-title",
                    "onDocumentHasTitle",
                    tr("With title", "タイトル付き"),
                ),
                ("pdf-save", "onSave", tr("On save", "保存時")),
                ("pdf-type", "onType", tr("As you type", "入力時")),
            ],
            disabled,
        ))
        .child(Label::new(hint).size(LabelSize::Small).color(Color::Muted))
        .when(
            !matches!(
                trigger,
                "never" | "onSave" | "onType" | "onDocumentHasTitle"
            ),
            |panel| {
                panel.child(Label::new(format!("exportPdf = {trigger}")).size(LabelSize::Small))
            },
        )
        .child(Label::new(tr("Automatic export location", "自動出力先")))
        .child(export_choices(
            "outputPath",
            output,
            &[
                (
                    "pdf-beside",
                    pdf_export::BESIDE,
                    tr("Next to source", "原稿と同じフォルダー"),
                ),
                (
                    "pdf-target",
                    pdf_export::TARGET,
                    tr("Project target folder", "プロジェクトの target 内"),
                ),
            ],
            disabled,
        ))
        .when(
            !matches!(output, pdf_export::BESIDE | pdf_export::TARGET),
            |panel| {
                panel.child(Label::new(format!("outputPath = {output}")).size(LabelSize::Small))
            },
        )
        .into_any_element()
}

fn tr(en: &'static str, ja: &'static str) -> &'static str {
    if ui::vez_i18n::enabled() { ja } else { en }
}

pub(crate) fn render(
    page: &SettingsWindow,
    scroll: &ScrollHandle,
    _: &mut Window,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    if matches!(page.current_file, crate::SettingsUiFile::Project(_)) {
        return project_settings(page.current_file.clone(), scroll, cx);
    }
    let flags = *cx.global::<Features>();
    let options = [
        (
            Feature::Follow,
            flags.follow,
            tr("Follow the source", "原稿に追従"),
            tr(
                "Start new previews with Follow enabled.",
                "プレビューを開いたときに原稿のカーソル位置に追従します。",
            ),
        ),
        (
            Feature::ClickOnly,
            flags.click_only,
            tr("Follow clicks only", "クリック時だけ追従"),
            tr(
                "Keep the page still while typing or moving with arrow keys.",
                "入力中や矢印キーでの移動中はページを動かしません。",
            ),
        ),
        (
            Feature::CursorRing,
            flags.cursor_ring,
            tr("Show cursor ring", "カーソル位置に丸を表示"),
            tr(
                "Mark the corresponding text when jumping.",
                "ジャンプした箇所を一時的に丸で示します。",
            ),
        ),
        (
            Feature::SaveOnly,
            flags.save_only,
            tr(
                "Refresh Live on save only",
                "保存時だけライブプレビューを更新",
            ),
            tr(
                "Keep the last saved view while typing. PDF export is separate.",
                "入力中は保存時の表示を保ちます。PDFの自動出力とは別の設定です。",
            ),
        ),
        (
            Feature::Partial,
            flags.partial,
            tr("Partial rendering", "部分描画"),
            tr(
                "Request visible pages first.",
                "表示中のページを優先します。",
            ),
        ),
        (
            Feature::DarkPreview,
            flags.dark_preview,
            tr("Dark preview", "ダークプレビュー"),
            tr(
                "Use dark pages in Live and PDF previews. Exported PDFs keep their original colors.",
                "ライブとPDFの表示を暗くします。出力するPDFの色は変わりません。",
            ),
        ),
        (
            Feature::Draft,
            flags.draft,
            "Draft",
            tr(
                "Replace heavy figures with placeholders in saved previews.",
                "保存した原稿のプレビューでは、重い図を枠で表示します。",
            ),
        ),
        (
            Feature::LowRam,
            flags.low_ram,
            "Low RAM",
            tr(
                "Pause Tinymist and display one rendered page at a time.",
                "Tinymistを一時停止し、1ページずつ表示します。PDFの自動出力も停止します。",
            ),
        ),
        (
            Feature::EditPdf,
            flags.edit_pdf,
            "Edit PDF (Preview)",
            tr(
                "Select text or a numbered equation in the PDF to edit the Typst source.",
                "PDFで文章や番号付きの数式を選択して、原稿を編集します。",
            ),
        ),
    ];
    let lang = if flags.japanese_ui {
        ToggleState::Selected
    } else {
        ToggleState::Unselected
    };
    let installation = cx.try_global::<Installation>().map(|i| i.0);
    v_flex()
        .id("typst-preferences")
        .size_full()
        .pt_2p5()
        .px_8()
        .pb_16()
        .gap_4()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .children(installation.map(|render| render(cx)))
        .child(
            Checkbox::new("vez-ui-ja", lang)
                .label(tr(
                    "Japanese UI (Preview) · 日本語表示",
                    "日本語表示（試験機能）",
                ))
                .on_click(cx.listener(|_, next: &ToggleState, _, cx| {
                    let Some(dir) = directory() else { return };
                    if let Err(e) = Feature::JapaneseUi.save(&dir, *next == ToggleState::Selected) {
                        eprintln!("Could not change the editor language: {e}");
                        return;
                    }
                    let features = Features::load();
                    ui::vez_i18n::set_enabled(features.japanese_ui);
                    cx.set_global(features);
                    cx.refresh_windows();
                    cx.notify();
                })),
        )
        .child(Label::new(tr("PDF reader", "PDFビューア")))
        .child(
            Checkbox::new(
                "pdf-window",
                if flags.pdf_window {
                    ToggleState::Selected
                } else {
                    ToggleState::Unselected
                },
            )
            .label(tr(
                "Open PDFs in a separate window",
                "PDFを別ウィンドウで開く",
            ))
            .on_click(cx.listener(|_, state: &ToggleState, _, cx| {
                let Some(dir) = directory() else {
                    return;
                };
                match Feature::PdfWindow.save(&dir, *state == ToggleState::Selected) {
                    Ok(()) => cx.set_global(Features::load()),
                    Err(e) => eprintln!("Cannot save PDF window preference: {e}"),
                }
                cx.notify();
            })),
        )
        .child(
            Label::new(if flags.pdf_window {
                tr(
                    "Ctrl+O opens a PDF in a separate window. Ctrl+Alt+O opens it in a tab.",
                    "Ctrl+O で別ウィンドウ、Ctrl+Alt+O で同じウィンドウのタブに開きます。",
                )
            } else {
                tr(
                    "Ctrl+O opens a PDF in a tab. Ctrl+Alt+O opens it in a separate window.",
                    "Ctrl+O で同じウィンドウのタブ、Ctrl+Alt+O で別ウィンドウに開きます。",
                )
            })
            .size(LabelSize::Small)
            .color(Color::Muted),
        )
        .child(export_settings(cx))
        .child(folder_options(cx))
        .child(Label::new(tr("For project fonts and output folders, select a project in Settings.","プロジェクトごとのフォントと出力先は、設定で対象プロジェクトを選んで変更できます。")).size(LabelSize::Small).color(Color::Muted))
        .child(language_options(cx))
        .child(writing_settings(cx))
        .child(Label::new(tr("Typst preview", "Typstプレビュー")))
        .children(
            options
                .into_iter()
                .map(|(feature, enabled, title, description)| {
                    let state = if enabled {
                        ToggleState::Selected
                    } else {
                        ToggleState::Unselected
                    };
                    v_flex()
                        .gap_1()
                        .child(
                            Checkbox::new(ElementId::from(feature.marker()), state)
                                .label(ui::vez_i18n::label(title))
                                .on_click(cx.listener(move |_, next: &ToggleState, _, cx| {
                                    let Some(dir) = directory() else { return };
                                    match feature.save(&dir, *next == ToggleState::Selected) {
                                        Ok(()) => cx.set_global(Features::load()),
                                        Err(e) => eprintln!("Could not save {title}: {e}"),
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Label::new(description)
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                        )
                }),
        )
        .into_any_element()
}

fn language_options(cx: &App) -> AnyElement {
    use serde_json::Value;
    let project = &SettingsStore::global(cx).merged_settings().project;
    let options = project
        .lsp
        .0
        .get("tinymist")
        .and_then(|s| s.settings.as_ref());
    let lang = &project.all_languages;
    let saved = lang
        .languages
        .0
        .get("Typst")
        .and_then(|t| t.format_on_save.as_ref())
        .or(lang.defaults.format_on_save.as_ref())
        .and_then(|v| serde_json::to_value(v).ok());
    let mut rows = v_flex().gap_2().child(Label::new("Tinymist"));
    let switches: &[&str] = &["true", "false"];
    let yes = &["enable", "disable"][..];
    let fields: &[(&str, &str, &str, &[&str])] = &[
        (
            "formatterMode",
            tr("Formatter", "整形ツール"),
            "typstyle",
            &["typstyle", "typstfmt", "disable"],
        ),
        (
            "format_on_save",
            tr("Format Typst on save", "保存時にTypstを整形"),
            "on",
            &["on", "off"],
        ),
        (
            "formatterPrintWidth",
            tr("Line width", "折り返し幅"),
            "120",
            &["80", "100", "120", "160"],
        ),
        (
            "formatterIndentSize",
            tr("Indent size", "字下げ幅"),
            "2",
            &["2", "4", "8"],
        ),
        (
            "formatterProseWrap",
            tr("Paragraph wrapping", "段落の折り返し"),
            "none",
            &["none", "fill", "sentence"],
        ),
        (
            "lint.enabled",
            tr("Lint", "静的チェック"),
            "false",
            switches,
        ),
        (
            "lint.when",
            tr("Run checks", "チェックのタイミング"),
            "onSave",
            &["onSave", "onType"],
        ),
        (
            "systemFonts",
            tr("System fonts", "システムフォント"),
            "true",
            switches,
        ),
        (
            "completion.symbol",
            tr("Symbol completion", "記号の補完"),
            "step",
            &["step", "stepless"],
        ),
        (
            "completion.postfix",
            tr("Postfix completion", "後置補完"),
            "true",
            switches,
        ),
        (
            "completion.postfixUfcs",
            tr("Complete function calls", "関数呼び出しを補完"),
            "true",
            switches,
        ),
        (
            "completion.postfixUfcsLeft",
            tr("Suggest left argument", "左引数の候補"),
            "true",
            switches,
        ),
        (
            "completion.postfixUfcsRight",
            tr("Suggest right argument", "右引数の候補"),
            "true",
            switches,
        ),
        (
            "inlayHints.packageVersionStatus",
            tr("Package version hints", "パッケージのバージョン表示"),
            "true",
            switches,
        ),
        (
            "semanticTokens",
            tr("Semantic highlighting", "意味に応じた色分け"),
            "enable",
            yes,
        ),
        (
            "compileStatus",
            tr("Compilation notifications", "組版状態の通知"),
            "enable",
            yes,
        ),
        (
            "exportTarget",
            tr("Export target", "出力先の形式"),
            "paged",
            &["paged", "html", "bundle"],
        ),
        (
            "projectResolution",
            tr("Project resolution", "プロジェクトの判定"),
            "singleFile",
            &["singleFile", "lockDatabase"],
        ),
        (
            "syntaxOnly",
            tr("Syntax only", "構文のみ"),
            "auto",
            &["auto", "enable", "disable", "onPowerSaving"],
        ),
    ];
    for &(key, title, default, values) in fields {
        let config = if key == "format_on_save" {
            saved.as_ref()
        } else {
            pdf_export::preference(options, key)
        };
        let current = config
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())
            })
            .unwrap_or_else(|| default.to_owned());
        let mut row = h_flex().flex_wrap().gap_1().child(Label::new(title));
        for &value in values {
            let caption = match value {
                "true" | "on" | "enable" => tr("On", "オン"),
                "false" | "off" | "disable" => tr("Off", "オフ"),
                "none" => tr("None", "なし"),
                "fill" => tr("Fill", "幅に合わせる"),
                "sentence" => tr("Sentence", "文ごと"),
                "onSave" => tr("On save", "保存時"),
                "onType" => tr("As you type", "入力時"),
                _ => value,
            };
            row = row.child(
                Button::new(format!("tm-{key}-{value}"), caption)
                    .toggle_state(value == current)
                    .disabled(
                        key != "format_on_save"
                            && options.is_some_and(|v| !v.is_null() && !v.is_object()),
                    )
                    .on_click(move |_, _, cx| {
                        SettingsStore::global(cx).update_settings_file(
                            <dyn fs::Fs>::global(cx),
                            move |settings, _| {
                                if key == "format_on_save" {
                                    if let Ok(mode) = serde_json::from_value(Value::from(value)) {
                                        settings
                                            .project
                                            .all_languages
                                            .languages
                                            .0
                                            .entry("Typst".into())
                                            .or_default()
                                            .format_on_save = Some(mode);
                                    }
                                } else {
                                    let server = settings
                                        .project
                                        .lsp
                                        .0
                                        .entry("tinymist".into())
                                        .or_default();
                                    let typed = serde_json::from_str(value)
                                        .unwrap_or_else(|_| Value::from(value));
                                    pdf_export::set_preference(&mut server.settings, key, typed);
                                }
                            },
                        );
                    }),
            );
        }
        if !values.contains(&current.as_str()) {
            row = row.child(Label::new(current));
        }
        rows = rows.child(row);
    }
    rows.into_any_element()
}

pub fn add_font_directory(path: String, cx: &mut App) {
    SettingsStore::global(cx).update_settings_file(<dyn fs::Fs>::global(cx), move |settings, _| {
        let server = settings.project.lsp.0.entry("tinymist".into()).or_default();
        let mut paths = pdf_export::preference(server.settings.as_ref(), "fontPaths")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        if paths.is_null() {
            paths = serde_json::json!([]);
        }
        if let Some(list) = paths.as_array_mut() {
            if !list.iter().any(|p| p.as_str() == Some(path.as_str())) {
                list.push(serde_json::Value::from(path.clone()));
            }
            pdf_export::set_preference(&mut server.settings, "fontPaths", paths);
        }
    });
}

fn writing_settings(cx: &mut Context<SettingsWindow>) -> AnyElement {
    let mut panel = v_flex().gap_2();
    let mut group = "";
    for &(en, ja, key, title, translated, _) in ui::vez_i18n::SWITCHES {
        if group != en {
            group = en;
            panel = panel.child(Label::new(tr(en, ja)));
        }
        let state = if ui::vez_i18n::option(key) {
            ToggleState::Selected
        } else {
            ToggleState::Unselected
        };
        panel = panel.child(
            Checkbox::new(ElementId::from(key), state)
                .label(tr(title, translated))
                .on_click(cx.listener(move |_, next: &ToggleState, _, cx| {
                    let Some(dir) = directory() else { return };
                    let value = if *next == ToggleState::Selected {
                        "on"
                    } else {
                        "off"
                    };
                    if let Err(err) = std::fs::create_dir_all(&dir)
                        .and_then(|_| std::fs::write(dir.join(key), value))
                    {
                        eprintln!("Could not save {key}: {err}");
                        return;
                    }
                    cx.set_global(Features::load());
                    cx.refresh_windows();
                    cx.notify();
                })),
        );
    }
    panel.into_any_element()
}

pub struct FolderPrompt(pub fn(String, &mut App) -> gpui::Task<Option<String>>);
impl gpui::Global for FolderPrompt {}

fn folder_options(cx: &mut Context<SettingsWindow>) -> AnyElement {
    let mut rows = v_flex()
        .gap_2()
        .child(Label::new(tr("After manual export", "手動の書き出し後")));
    let Some(dir) = directory() else {
        return rows.into_any_element();
    };
    for ext in ["pdf", "png", "svg"] {
        let path = dir.join(format!("open-{ext}"));
        let value = std::fs::read_to_string(&path)
            .unwrap_or_else(|_| if ext == "pdf" { "ask" } else { "save" }.to_string());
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
            let path = path.clone();
            row = row.child(
                Button::new(format!("open-{ext}-{id}"), title)
                    .toggle_state(value == id)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        if let Some(parent) = path.parent()
                            && std::fs::create_dir_all(parent).is_ok()
                        {
                            if id == "ask" {
                                let _ = std::fs::remove_file(&path);
                            } else {
                                let _ = std::fs::write(&path, id);
                            }
                        }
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
                        "./".to_owned()
                    } else {
                        images.clone()
                    },
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    let Some(prompt) = cx.try_global::<FolderPrompt>().map(|p| p.0) else {
                        return;
                    };
                    let request = prompt(images.clone(), cx);
                    let dir = dir.clone();
                    cx.spawn(async move |this, cx| {
                        if let Some(name) = request.await
                            && ui::vez_i18n::valid_folder(&name)
                            && std::fs::create_dir_all(&dir)
                                .and_then(|_| std::fs::write(dir.join("image-folder"), name))
                                .is_ok()
                        {
                            this.update(cx, |_, cx| cx.notify()).ok();
                        }
                    })
                    .detach();
                })),
            ),
    )
    .into_any_element()
}

fn project_settings(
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
        .child(Label::new(tr(
            "Project · Tinymist",
            "プロジェクト · Tinymist",
        )));
    if store.error_for_file(file.to_settings()).is_some()
        || options.is_some_and(|v| !v.is_object() && !v.is_null())
    {
        return rows.child("Check .zed/settings.json").into_any_element();
    }
    for field in [
        "exportPdf",
        "outputPath",
        "fontPaths",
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
            let value = if field == "inputs" {
                format!("{} inputs", setting.as_object().map_or(0, |v| v.len()))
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
        rows = rows.child("Check fontPaths in .zed/settings.json");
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
                Button::new(("remove-project-font", i), tr("Remove", "解除")).on_click(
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
                    "Add project font folder…",
                    "プロジェクトにフォントフォルダーを追加…",
                ),
            )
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
        rows = rows.child("Check outputPath in .zed/settings.json");
    }
    let clear = file.clone();
    rows.child(
        Button::new(
            "project-output",
            tr("Automatic PDF folder…", "PDF の自動出力先…"),
        )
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
            tr("Use user export location", "ユーザーの出力先を使用"),
        )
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
        }
    }) {
        eprintln!("Could not update project settings: {err}");
    }
}
