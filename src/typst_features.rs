// SPDX-License-Identifier: GPL-3.0-or-later
use crate::SettingsWindow;
use gpui::ReadGlobal as _;
use gpui::{ScrollHandle, prelude::*};
use settings::{
    MergeFromTrait as _, SettingsFile, SettingsStore, VezAfterImage, VezAfterPdf,
    VezBibliographyStyle, VezDoiPaste, VezDoubleClick, VezSettings,
};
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
    pub pause_on_scroll: bool,
    pub doi_paste: VezDoiPaste,
    pub bibliography_style: VezBibliographyStyle,
    pub source_double_click: VezDoubleClick,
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
    pub fn init(cx: &mut App) {
        let store = SettingsStore::global(cx);
        let mut previous = store.merged_settings().vez.clone();
        let mut initial = previous.as_deref().cloned().unwrap_or_default();
        if let Some(mut legacy) = legacy_settings() {
            import_preferences(legacy.clone(), cx);
            legacy.merge_from(&initial);
            initial = legacy;
        }
        Self::apply(initial, cx);
        cx.observe_global::<SettingsStore>(move |cx| {
            let next = &SettingsStore::global(cx).merged_settings().vez;
            if next != &previous {
                previous = next.clone();
                Self::apply(previous.as_deref().cloned().unwrap_or_default(), cx);
                cx.refresh_windows();
            }
        })
        .detach();
    }

    fn apply(mut settings: VezSettings, cx: &mut App) {
        ui::vez_i18n::set_options(|key, default| {
            settings
                .writing_switch(key)
                .and_then(|v| *v)
                .unwrap_or(default)
        });
        let preview = settings.preview.unwrap_or_default();
        let pdf = settings.pdf.unwrap_or_default();
        let japanese_ui = settings.japanese_ui.unwrap_or(false);
        ui::vez_i18n::set_enabled(japanese_ui);
        let doi_paste = settings
            .writing
            .as_ref()
            .and_then(|w| w.doi_paste)
            .unwrap_or_default();
        let bibliography_style = settings
            .writing
            .as_ref()
            .and_then(|w| w.bibliography_style)
            .unwrap_or_default();
        ui::vez_i18n::set_image_folder(
            settings
                .writing
                .and_then(|w| w.image_folder)
                .unwrap_or_default(),
        );
        let open = |v: Option<VezAfterImage>| match v.unwrap_or_default() {
            VezAfterImage::Save => "save",
            VezAfterImage::Vez => "vez",
            VezAfterImage::System => "system",
        };
        *EXPORT_ACTIONS.write().unwrap() = [
            match pdf.after_pdf.unwrap_or_default() {
                VezAfterPdf::Ask => "ask",
                VezAfterPdf::Save => "save",
                VezAfterPdf::Vez => "vez",
                VezAfterPdf::System => "system",
            },
            open(pdf.after_png),
            open(pdf.after_svg),
        ];
        cx.set_global(Self {
            japanese_ui,
            doi_paste,
            bibliography_style,
            dark_preview: preview.dark.unwrap_or(false),
            edit_pdf: pdf.edit.unwrap_or(false),
            draft: preview.draft.unwrap_or(true),
            low_ram: preview.low_ram.unwrap_or(true),
            follow: preview.follow.unwrap_or(true),
            click_only: preview.click_only.unwrap_or(false),
            pause_on_scroll: preview.pause_on_scroll.unwrap_or(true),
            source_double_click: preview.source_double_click.unwrap_or_default(),
            cursor_ring: preview.cursor_ring.unwrap_or(true),
            save_only: preview.save_only.unwrap_or(false),
            partial: preview.partial.unwrap_or(true),
            pdf_window: pdf.separate_window.unwrap_or(false),
        });
    }
}

static EXPORT_ACTIONS: std::sync::RwLock<[&str; 3]> =
    std::sync::RwLock::new(["ask", "save", "save"]);

pub fn export_actions() -> [&'static str; 3] {
    *EXPORT_ACTIONS.read().unwrap()
}

fn compact(data: &mut VezSettings) {
    macro_rules! prune {
        ($($field:ident),+) => { $(if data.$field.as_ref().is_some_and(|v| *v == Default::default()) { data.$field = None; })+ };
    }
    prune!(preview, pdf, status, writing, checks, panel);
}

fn update_vez(
    cx: &mut App,
    change: impl FnOnce(&mut VezSettings, &mut VezSettings) + Send + 'static,
) {
    let store = SettingsStore::global(cx);
    let mut parent = store
        .get_content_for_file(SettingsFile::Global)
        .and_then(|s| s.vez.as_deref())
        .cloned()
        .unwrap_or_default();
    let has_errors = store.error_for_file(SettingsFile::User).is_some();
    store.update_settings_file(<dyn fs::Fs>::global(cx), move |settings, _| {
        let data = settings.vez.get_or_insert_default();
        change(data, &mut parent);
        // A group that looks empty after fallible deserialization may
        // still contain the user's mistyped key. Edit the leaf only.
        if has_errors {
            return;
        }
        compact(data);
        if **data == VezSettings::default() {
            settings.vez = None;
        }
    });
}

fn flag(data: &mut VezSettings, feature: Feature) -> &mut Option<bool> {
    match feature {
        Feature::JapaneseUi => &mut data.japanese_ui,
        Feature::PdfWindow => &mut data.pdf.get_or_insert_default().separate_window,
        Feature::EditPdf => &mut data.pdf.get_or_insert_default().edit,
        Feature::DarkPreview => &mut data.preview.get_or_insert_default().dark,
        Feature::Draft => &mut data.preview.get_or_insert_default().draft,
        Feature::LowRam => &mut data.preview.get_or_insert_default().low_ram,
        Feature::ClickOnly => &mut data.preview.get_or_insert_default().click_only,
        Feature::PauseOnScroll => &mut data.preview.get_or_insert_default().pause_on_scroll,
        Feature::Follow => &mut data.preview.get_or_insert_default().follow,
        Feature::CursorRing => &mut data.preview.get_or_insert_default().cursor_ring,
        Feature::SaveOnly => &mut data.preview.get_or_insert_default().save_only,
        Feature::Partial => &mut data.preview.get_or_insert_default().partial,
        Feature::Statistics => unreachable!("legacy switch"),
    }
}

pub fn set_research(changes: Vec<(&'static str, bool)>, cx: &mut App) {
    update_vez(cx, move |data, parent| {
        for (key, enabled) in changes {
            let inherited = parent.writing_switch(key).and_then(|v| *v).unwrap_or(false);
            if let Some(slot) = data.writing_switch(key) {
                *slot = (enabled != inherited).then_some(enabled);
            }
        }
    });
}

pub fn set_rdkit(enabled: bool, cx: &mut App) {
    update_switch("rdkit", false, enabled, cx);
}

fn update_switch(key: &'static str, default: bool, value: bool, cx: &mut App) {
    update_vez(cx, move |data, parent| {
        let inherited = parent.writing_switch(key).and_then(|v| *v).unwrap_or(default);
        if let Some(slot) = data.writing_switch(key) {
            *slot = (value != inherited).then_some(value);
        }
    });
}

fn set_flag(feature: Feature, enabled: bool, cx: &mut App) {
    update_vez(cx, move |data, parent| {
        *flag(data, feature) =
            (enabled != flag(parent, feature).unwrap_or(feature.default_on())).then_some(enabled);
    })
}

fn set_export(data: &mut VezSettings, parent: &mut VezSettings, ext: &str, id: &str) {
    let dst = data.pdf.get_or_insert_default();
    let inherited = parent.pdf.get_or_insert_default();
    if ext == "pdf" {
        let choice = match id {
            "system" => VezAfterPdf::System,
            "vez" => VezAfterPdf::Vez,
            "save" => VezAfterPdf::Save,
            _ => VezAfterPdf::Ask,
        };
        dst.after_pdf = (choice != inherited.after_pdf.unwrap_or_default()).then_some(choice);
    } else {
        let choice = match id {
            "system" => VezAfterImage::System,
            "vez" => VezAfterImage::Vez,
            _ => VezAfterImage::Save,
        };
        let (field, base) = if ext == "png" {
            (&mut dst.after_png, inherited.after_png)
        } else {
            (&mut dst.after_svg, inherited.after_svg)
        };
        *field = (choice != base.unwrap_or_default()).then_some(choice);
    }
}

// Read the old switches once. Never use them as permanent defaults: deleting
// a JSON key must restore the built-in value, including after a restart.
fn legacy_settings() -> Option<VezSettings> {
    if paths::config_dir().join(".vez-settings-imported").is_file() {
        return None;
    }
    let dir = directory()?;
    if !dir.is_dir() {
        return None;
    }
    let mut data = VezSettings::default();
    use Feature::*;
    for feature in [
        JapaneseUi,
        PdfWindow,
        EditPdf,
        DarkPreview,
        Draft,
        LowRam,
        ClickOnly,
        Follow,
        CursorRing,
        SaveOnly,
        Partial,
    ] {
        let value = feature.enabled(Some(&dir));
        if value != feature.default_on() {
            *flag(&mut data, feature) = Some(value);
        }
    }
    ui::vez_i18n::load_options(Some(&dir), Statistics.enabled(Some(&dir)));
    for &(_, _, key, _, _, default) in ui::vez_i18n::SWITCHES {
        let value = ui::vez_i18n::option(key);
        if value != default
            && let Some(slot) = data.writing_switch(key)
        {
            *slot = Some(value);
        }
    }
    if let Ok(name) = std::fs::read_to_string(dir.join("image-folder"))
        && !name.is_empty()
        && ui::vez_i18n::valid_folder(&name)
    {
        data.writing.get_or_insert_default().image_folder = Some(name);
    }
    for ext in ["pdf", "png", "svg"] {
        if let Ok(id) = std::fs::read_to_string(dir.join(format!("open-{ext}"))) {
            set_export(&mut data, &mut VezSettings::default(), ext, &id);
        }
    }
    compact(&mut data);
    (data != VezSettings::default()).then_some(data)
}

fn import_preferences(legacy: VezSettings, cx: &mut App) {
    let store = SettingsStore::global(cx);
    if store.error_for_file(SettingsFile::User).is_some() {
        return;
    }
    let done =
        store.update_settings_file_with_completion(<dyn fs::Fs>::global(cx), move |settings, _| {
            let mut data = legacy;
            if let Some(existing) = settings.vez.as_deref() {
                data.merge_from(existing);
            }
            settings.vez = Some(Box::new(data));
        });
    cx.spawn(async move |_| {
        if matches!(done.await, Ok(Ok(()))) {
            let _ = std::fs::write(paths::config_dir().join(".vez-settings-imported"), b"1");
        }
    })
    .detach();
}

#[path = "pdf_export.rs"]
mod pdf_export;

fn save_language_option(
    cx: &mut App,
    key: &'static str,
    value: &'static str,
    default: &'static str,
) {
    use serde_json::Value;
    let store = SettingsStore::global(cx);
    let global = store.get_content_for_file(SettingsFile::Global);
    let builtin = store.raw_default_settings();
    let typed = |s: &str| serde_json::from_str::<Value>(s).unwrap_or_else(|_| Value::from(s));
    if key == "format_on_save" {
        // A user-wide formatting preference also overrides built-in and
        // system language defaults. Only save a Typst-specific exception.
        let base = global
            .into_iter()
            .chain([builtin])
            .find_map(|content| {
                let lang = &content.project.all_languages;
                lang.languages
                    .0
                    .get("Typst")
                    .and_then(|v| v.format_on_save.as_ref())
                    .or(lang.defaults.format_on_save.as_ref())
            })
            .cloned();
        store.update_settings_file(<dyn fs::Fs>::global(cx), move |settings, _| {
            let user = &mut settings.project.all_languages;
            let inherited = user.defaults.format_on_save.as_ref().or(base.as_ref());
            let Ok(mode) = serde_json::from_value(Value::from(value)) else {
                return;
            };
            let language = user.languages.0.entry("Typst".into()).or_default();
            language.format_on_save = (inherited != Some(&mode)).then_some(mode);
            if *language == Default::default() {
                user.languages.0.remove("Typst");
            }
        });
        return;
    }
    let inherited = global
        .into_iter()
        .chain([builtin])
        .find_map(|settings| {
            pdf_export::preference(
                settings.project.lsp.0.get("tinymist")?.settings.as_ref(),
                key,
            )
        })
        .cloned()
        .unwrap_or_else(|| typed(default));
    let value = typed(value);
    store.update_settings_file(<dyn fs::Fs>::global(cx), move |settings, _| {
        let lsp = &mut settings.project.lsp.0;
        let server = lsp.entry("tinymist".into()).or_default();
        pdf_export::store_preference(&mut server.settings, key, value, &inherited);
        if *server == Default::default() {
            lsp.remove("tinymist");
        }
    });
}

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
                .tooltip(move |_, cx| {
                    ui::Tooltip::with_meta(
                        format!("lsp.tinymist.settings.{key}"),
                        None,
                        if key == "exportPdf" {
                            tr(
                                "Choose when to write a PDF automatically.",
                                "PDFの書き出しを行うタイミングを選びます。",
                            )
                        } else {
                            tr(
                                "Choose the destination for automatic exports.",
                                "自動出力したPDFの保存先を選びます。",
                            )
                        },
                        cx,
                    )
                })
                .toggle_state(selected == value)
                .disabled(disabled)
                .on_click(move |_, _, cx| {
                    let default = if key == "exportPdf" {
                        "never"
                    } else {
                        pdf_export::BESIDE
                    };
                    save_language_option(cx, key, value, default);
                })
        })
        .collect::<Vec<_>>();
    h_flex()
        .flex_wrap()
        .gap_1()
        .children(buttons)
        .into_any_element()
}

fn preference_warning(key: &str, issue: pdf_export::PreferenceIssue) -> ui::Label {
    use pdf_export::PreferenceIssue::*;
    let message = match issue {
        Parent => tr(
            "Check the enclosing object in settings.json.",
            "settings.json で上位項目をオブジェクトにしてください。",
        ),
        Boolean => tr(
            "Use true or false without quotes.",
            "引用符を付けずに true または false を指定してください。",
        ),
        Integer => tr(
            "Use a non-negative integer.",
            "0 以上の整数で指定してください。",
        ),
        Text => tr("Use a string.", "文字列で指定してください。"),
    };
    Label::new(format!("{key} · {message}"))
        .size(LabelSize::Small)
        .color(Color::Warning)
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
        .children(["exportPdf", "outputPath"].into_iter().filter_map(|key| {
            pdf_export::preference_issue(options, key, "never")
                .map(|issue| preference_warning(key, issue))
        }))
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
            Feature::PauseOnScroll,
            flags.pause_on_scroll,
            tr("Pause following on scroll", "手動スクロールで追従を停止"),
            tr(
                "Use the crosshair to return to the cursor and resume following.",
                "照準ボタンでカーソル位置へ戻り、追従を再開します。",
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
        .child(h_flex().flex_wrap().gap_2().child(
            Button::new("vez-edit-settings", tr("Edit settings.json", "settings.json を編集"))
                .on_click(cx.listener(|page, _, win, cx| page.open_current_settings_file(win, cx))),
        ).child(Label::new(tr("Hover over an option for details.", "項目にマウスを合わせると説明が表示されます。")).size(LabelSize::Small).color(Color::Muted)))
        .child(
            Checkbox::new("vez-ui-ja", lang)
                .tooltip(|_,cx| ui::Tooltip::with_meta("vez.japanese_ui",None,tr("Show supported menus and controls in Japanese.", "対応するメニューやボタンを日本語で表示します。"),cx))
                .label(tr(
                    "Japanese UI (Preview) · 日本語表示",
                    "日本語表示（試験機能）",
                ))
                .on_click(cx.listener(|_, next: &ToggleState, _, cx| {
                    set_flag(Feature::JapaneseUi, *next == ToggleState::Selected, cx);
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
            .tooltip(ui::Tooltip::text("vez.pdf.separate_window"))
            .on_click(cx.listener(|_, state: &ToggleState, _, cx| {
                set_flag(Feature::PdfWindow, *state == ToggleState::Selected, cx);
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
        .child(citation_choices(flags.doi_paste, flags.bibliography_style))
        .child(Label::new(tr("Typst preview", "Typstプレビュー")))
        .child(double_click_choices(flags.source_double_click))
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
                                .tooltip(move |_,cx| {
                                    use Feature::*;
                                    let key = match feature {
                                        Follow => "vez.preview.follow",
                                        PauseOnScroll => "vez.preview.pause_on_scroll",
                                        ClickOnly => "vez.preview.click_only",
                                        CursorRing => "vez.preview.cursor_ring",
                                        SaveOnly => "vez.preview.save_only",
                                        Partial => "vez.preview.partial",
                                        DarkPreview => "vez.preview.dark",
                                        LowRam => "vez.preview.low_ram",
                                        Draft => "vez.preview.draft",
                                        EditPdf => "vez.pdf.edit",
                                        _ => "vez",
                                    };
                                    ui::Tooltip::with_meta(key, None, description, cx)
                                })
                                .on_click(cx.listener(move |_, next: &ToggleState, _, cx| {
                                    set_flag(feature, *next == ToggleState::Selected, cx);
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

fn citation_choices(paste: VezDoiPaste, style: VezBibliographyStyle) -> impl IntoElement {
    let row = |label: &'static str, items: Vec<(&'static str, &'static str, bool)>| {
        v_flex().gap_1().child(Label::new(label)).child(
            h_flex().flex_wrap().gap_1().children(items.into_iter().map(|(id, title, active)| {
                Button::new(id, title).toggle_state(active)
                    .tooltip(move |_,cx| ui::Tooltip::with_meta(if id.starts_with("doi-") {"vez.writing.doi_paste"} else {"vez.writing.bibliography_style"}, None, if id.starts_with("doi-") {
                        tr("Convert only a single DOI pasted in a local Typst document.", "ローカルのTypst原稿で DOI を単独で貼り付けたときに適用します。")
                    } else {
                        tr("Existing bibliographies keep their style.", "既存の参考文献の書式は変更しません。")
                    },cx))
                    .on_click(move |_,_,cx| update_vez(cx,move |data,parent| {
                        let inherited = parent.writing.as_ref();
                        let w = data.writing.get_or_insert_default();
                        if id.starts_with("doi-") {
                            let choice = match id {
                                "doi-cite" => VezDoiPaste::Cite,
                                "doi-refs" => VezDoiPaste::References,
                                _ => VezDoiPaste::Text,
                            };
                            let default = inherited.and_then(|w| w.doi_paste).unwrap_or_default();
                            w.doi_paste = (choice != default).then_some(choice);
                        } else {
                            let choice = match id {
                                "bib-apa" => VezBibliographyStyle::Apa,
                                "bib-chicago" => VezBibliographyStyle::Chicago,
                                "bib-mla" => VezBibliographyStyle::Mla,
                                _ => VezBibliographyStyle::Ieee,
                            };
                            let default = inherited.and_then(|w| w.bibliography_style).unwrap_or_default();
                            w.bibliography_style = (choice != default).then_some(choice);
                        }
                    }))
            }))
        )
    };
    v_flex().gap_1()
        .child(row(tr("Paste a DOI", "DOIを貼り付けたとき"), vec![
            ("doi-text",tr("Keep text","そのまま"),paste==VezDoiPaste::Text),
            ("doi-cite",tr("Cite in text","本文に引用"),paste==VezDoiPaste::Cite),
            ("doi-refs",tr("References only","参考文献だけ"),paste==VezDoiPaste::References),
        ]))
        .child(Label::new(tr("Citation modes send new DOIs to doi.org and save the result in a .bib file.", "引用・参考文献への変換では、新しいDOIをdoi.orgに送信し、書誌情報を.bibに保存します。")).size(LabelSize::Small).color(Color::Muted))
        .child(row(tr("New bibliography style","新規参考文献の書式"),vec![
            ("bib-ieee","IEEE",style==VezBibliographyStyle::Ieee),
            ("bib-apa","APA",style==VezBibliographyStyle::Apa),
            ("bib-chicago","Chicago",style==VezBibliographyStyle::Chicago),
            ("bib-mla","MLA",style==VezBibliographyStyle::Mla),
        ]))
}

fn double_click_choices(current: VezDoubleClick) -> impl IntoElement {
    use VezDoubleClick::*;
    v_flex()
        .gap_1()
        .child(Label::new(tr(
            "Double-click in the source",
            "原稿をダブルクリックしたとき",
        )))
        .child(
            h_flex().gap_1().flex_wrap().children(
                [
                    ("select-word", SelectWord, tr("Select word", "単語を選択")),
                    ("reveal-once", RevealOnce, tr("Show once", "一度だけ移動")),
                    (
                        "resume-follow",
                        ResumeFollow,
                        tr("Resume following", "移動して追従を再開"),
                    ),
                ]
                .into_iter()
                .map(move |(id, choice, name)| {
                    Button::new(id, name)
                        .tooltip(move |_,cx| ui::Tooltip::with_meta("vez.preview.source_double_click", None, match choice {
                            SelectWord => tr("Select a word as usual.", "通常どおり単語を選択します。"),
                            RevealOnce => tr("Center the clicked location in Live without changing Follow.", "クリックした箇所を Live の中央に表示します。追従のオン・オフは変わりません。"),
                            ResumeFollow => tr("Center the clicked location in Live and turn on Follow.", "クリックした箇所を Live の中央に表示し、追従をオンにします。"),
                        }, cx))
                        .toggle_state(choice == current)
                        .on_click(move |_, _, cx| {
                            update_vez(cx, move |data, parent| {
                                let inherited = parent
                                    .preview
                                    .as_ref()
                                    .and_then(|p| p.source_double_click)
                                    .unwrap_or_default();
                                data.preview.get_or_insert_default().source_double_click =
                                    (choice != inherited).then_some(choice);
                            });
                        })
                }),
            ),
        )
        .child(
            Label::new(tr(
                "With a live preview open, drag to select text when double-clicking jumps.",
                "移動を選ぶと、Live 表示中はドラッグで文字を選択します。",
            ))
            .size(LabelSize::Small)
            .color(Color::Muted),
        )
}

include!("setting_help.rs");

fn language_options(cx: &App) -> AnyElement {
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
        let issue = if key == "format_on_save" {
            None
        } else {
            pdf_export::preference_issue(options, key, default)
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
                    .tooltip(move |_, cx| language_help(key, cx))
                    .toggle_state(issue.is_none() && value == current)
                    .disabled(issue == Some(pdf_export::PreferenceIssue::Parent))
                    .on_click(move |_, _, cx| {
                        save_language_option(cx, key, value, default);
                    }),
            );
        }
        if let Some(issue) = issue {
            row = row.child(preference_warning(key, issue));
        } else if !values.contains(&current.as_str()) {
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
    for &(en, ja, key, title, translated, default) in ui::vez_i18n::SWITCHES {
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
                .tooltip(move |_, cx| writing_help(key, cx))
                .on_click(cx.listener(move |_, next: &ToggleState, _, cx| {
                    update_switch(key, default, *next == ToggleState::Selected, cx);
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
                        ui::Tooltip::with_meta(
                            format!("vez.pdf.after_{ext}"),
                            None,
                            tr(
                                "Choose what opens after a manual export.",
                                "手動で書き出したファイルをどのアプリで開くか選びます。",
                            ),
                            cx,
                        )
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
                        "./".to_owned()
                    } else {
                        images.clone()
                    },
                )
                .tooltip(|_, cx| {
                    ui::Tooltip::with_meta(
                        "vez.writing.image_folder",
                        None,
                        tr(
                            "Use a relative folder such as figures/plots.",
                            "図/実験 のような相対フォルダーを指定します。",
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
        .child(
            Button::new(
                "vez-project-json",
                tr("Edit .zed/settings.json", ".zed/settings.json を編集"),
            )
            .on_click(cx.listener(|page, _, win, cx| page.open_current_settings_file(win, cx))),
        )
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
