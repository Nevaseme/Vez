// SPDX-License-Identifier: GPL-3.0-or-later
use crate::SettingsWindow;
use gpui::{ScrollHandle, prelude::*};
use ui::{Checkbox, ToggleState, prelude::*};

#[path = "preview_options.rs"]
mod preview_options;
use preview_options::Feature;

#[derive(Clone, Copy)]
pub struct Features {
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
            dark_preview: Feature::DarkPreview.enabled(dir.as_deref()),
            edit_pdf: Feature::EditPdf.enabled(dir.as_deref()),
            draft: Feature::Draft.enabled(dir.as_deref()),
            low_ram: Feature::LowRam.enabled(dir.as_deref()),
        }
    }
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
            "Dark preview",
            "Use dark pages in Live and PDF previews. Exported PDFs keep their original colors.",
        ),
        (
            Feature::Draft,
            flags.draft,
            "Draft",
            "Replace heavy figures with placeholders in saved previews.",
        ),
        (
            Feature::LowRam,
            flags.low_ram,
            "Low RAM",
            "Pause Tinymist and display one rendered page at a time.",
        ),
        (
            Feature::EditPdf,
            flags.edit_pdf,
            "Edit PDF (Preview)",
            "Select text or a numbered equation in the PDF to edit the Typst source.",
        ),
    ];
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
        .child(Label::new("Typst preview"))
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
                                .label(title)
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
