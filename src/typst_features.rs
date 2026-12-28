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
    pub fn load() -> Self {
        let dir = directory();
        Self {
            japanese_ui: Feature::JapaneseUi.enabled(dir.as_deref()),
            dark_preview: Feature::DarkPreview.enabled(dir.as_deref()),
            edit_pdf: Feature::EditPdf.enabled(dir.as_deref()),
            draft: Feature::Draft.enabled(dir.as_deref()),
            low_ram: Feature::LowRam.enabled(dir.as_deref()),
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
                ("pdf-save", "onSave", tr("On save", "保存時")),
                ("pdf-type", "onType", tr("As you type", "入力時")),
            ],
            disabled,
        ))
        .child(Label::new(hint).size(LabelSize::Small).color(Color::Muted))
        .when(!matches!(trigger, "never" | "onSave" | "onType"), |panel| {
            panel.child(Label::new(format!("exportPdf = {trigger}")).size(LabelSize::Small))
        })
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
    _: &SettingsWindow,
    scroll: &ScrollHandle,
    _: &mut Window,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let flags = *cx.global::<Features>();
    let options = [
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
        .child(export_settings(cx))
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
