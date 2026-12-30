// SPDX-License-Identifier: GPL-3.0-or-later
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use settings_macros::MergeFrom;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, MergeFrom, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum VezDoiPaste {
    #[default]
    Text,
    Cite,
    References,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, MergeFrom, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum VezBibliographyStyle {
    #[default]
    Ieee,
    Apa,
    Chicago,
    Mla,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, MergeFrom, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum VezDoubleClick {
    #[default]
    SelectWord,
    RevealOnce,
    ResumeFollow,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, MergeFrom, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum VezAfterPdf {
    #[default]
    Ask,
    Save,
    Vez,
    System,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, MergeFrom, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum VezAfterImage {
    #[default]
    Save,
    Vez,
    System,
}

// Keep Zed's normal settings warning and JSON editor action. Recover per
// field so a typo cannot disable other preferences in the same section.
fn report<E: serde::de::Error>(message: String) -> Result<(), E> {
    let mut reported = false;
    crate::fallible_options::recover_deserialization_error(&mut |record| {
        record(&message);
        reported = true;
    });
    if reported {
        Ok(())
    } else {
        Err(E::custom(message))
    }
}

#[path = "vez_folder.rs"]
mod folder;

macro_rules! section {
    ($name:ident, $path:literal, { $($field:ident: $ty:ty => $help:literal,)* }) => {
        #[derive(Debug, Clone, PartialEq, Default, Serialize, JsonSchema, MergeFrom)]
        #[serde(deny_unknown_fields)]
        pub struct $name {
            $(
                #[doc = $help]
                #[serde(skip_serializing_if = "Option::is_none")]
                pub $field: Option<$ty>,
            )*
        }
        impl $name {
            pub fn help(field: &str) -> (&'static str, &'static str) {
                match field {
                    $(stringify!($field) => (concat!($path, ".", stringify!($field)), $help),)*
                    _ => ($path, ""),
                }
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
                let fields = match serde_json::Map::<String, serde_json::Value>::deserialize(input) {
                    Ok(fields) => fields,
                    Err(error) if $path != "vez" => return Err(error),
                    Err(_) => {
                        report("vez: expected an object".to_owned())?;
                        return Ok(Self::default());
                    }
                };
                let mut result = Self::default();
                for (key, value) in fields {
                    match key.as_str() {
                        $(stringify!($field) => {
                            if value.is_null() { continue; }
                            if key == "image_folder" && value.as_str().is_some_and(|v| !folder::valid_folder(v)) {
                                report(format!("{}.{}: use a relative folder such as figures/plots, without ..", $path, key))?;
                                continue;
                            }
                            match <$ty>::deserialize(&value) {
                                Ok(v) => result.$field = Some(v),
                                Err(_) => {
                                    let expected = match stringify!($ty) {
                                        "bool" => "true or false",
                                        "String" => "a string",
                                        "VezDoubleClick" => "select_word, reveal_once or resume_follow",
                                        "VezAfterPdf" => "ask, save, vez or system",
                                        "VezAfterImage" => "save, vez or system",
                                        _ => "an object",
                                    };
                                    report(format!("{}.{}: expected {expected}", $path, key))?;
                                }
                            }
                        },)*
                        _ => report(format!("{}.{key}: unknown setting", $path))?,
                    }
                }
                Ok(result)
            }
        }
    }
}

section!(VezSettings, "vez", {
    japanese_ui: bool => "Show supported menus and controls in Japanese. English is the default.",
    preview: VezPreviewSettings => "Live preview and document navigation.",
    pdf: VezPdfSettings => "PDF reader and file export.",
    status: VezStatusSettings => "Typst status bar.",
    writing: VezWritingSettings => "Typing, images and writing tools.",
    panel: VezPanelSettings => "Document navigation panel.",
    checks: VezCheckSettings => "Manuscript checks.",
});

section!(VezPreviewSettings, "vez.preview", {
    follow: bool => "Follow the source cursor when a Live preview opens. Enabled by default.",
    always_follow: bool => "Keep the current line centered in Live. Scrolling pauses movement until you next click, type or move the cursor in the source.",
    pause_on_scroll: bool => "Pause following when you scroll Live. Use the crosshair to return to the cursor. Enabled by default.",
    click_only: bool => "Follow clicks in the source but keep the page still while typing or moving with arrow keys.",
    source_double_click: VezDoubleClick => "Double-click to select a word (select_word, default), center the clicked location in Live without changing Follow (reveal_once) or center it and turn on Follow (resume_follow). Drag to select text when using either jump mode.",
    cursor_ring: bool => "Briefly mark the matching position in Live when the source cursor moves.",
    save_only: bool => "Refresh Live only after saving. This does not enable PDF export.",
    partial: bool => "Render visible pages first to reduce work in long documents.",
    dark: bool => "Use dark paper in Live and PDF views without changing exported files.",
    draft: bool => "Offer Draft mode, which replaces heavy figures with placeholders.",
    low_ram: bool => "Offer Low RAM mode, which pauses background work and automatic PDF export.",
    auto_root: bool => "Find the main document when opening a preview from an included chapter.",
});

section!(VezPdfSettings, "vez.pdf", {
    separate_window: bool => "Open PDFs in a separate window by default. Ctrl+Alt+O uses the opposite choice.",
    edit: bool => "Enable experimental editing of the Typst source from PDF mode.",
    after_pdf: VezAfterPdf => "After exporting a single PDF, ask (default), save only, or open with Vez or the system app.",
    after_png: VezAfterImage => "After PNG export, save only (default) or open with Vez or the system app.",
    after_svg: VezAfterImage => "After SVG export, save only (default) or open with Vez or the system app.",
    context_export: bool => "Show export commands for saved Typst files in the project panel.",
});

section!(VezStatusSettings, "vez.status", {
    enabled: bool => "Show Typst information in the status bar.",
    compile_state: bool => "Show whether the document is compiling or has errors.",
    characters: bool => "Show the character count in the status bar.",
    words: bool => "Show the word count in the status bar.",
    pages: bool => "Show the compiled page count in the status bar.",
    source_name: bool => "Show which source file is being compiled in the status bar.",
});

section!(VezWritingSettings, "vez.writing", {
    doi_paste: VezDoiPaste => "Paste a DOI as text (default), a citation, or a bibliography entry only. The last two options send new identifiers to doi.org.",
    bibliography_style: VezBibliographyStyle => "Style for new Typst bibliographies. Existing styles in the document take priority.",
    image_folder: String => "Folder for pasted images, relative to the source or project root. Use forward slashes, for example figures/plots.",
    template: bool => "Offer templates when inserting a new Typst document.",
    paste_project: bool => "Resolve the pasted image folder from the project root instead of the source folder.",
    drag_contents: bool => "Show the figure inside its moving frame while arranging a Live preview.",
    paste_tables: bool => "Convert spreadsheet ranges pasted on an empty line to editable Typst tables.",
    paste: bool => "Save pasted images and insert the corresponding Typst code.",
    drop_files: bool => "Insert Typst code when dropping a supported file onto the source.",
    comments: bool => "Continue // comments on the next line when you press Enter.",
    plots: bool => "Plot numeric columns from CSV, Excel and MATLAB files. Install or remove files in Writing tools → Research tools.",
    regression: bool => "Fit polynomials, exponential or Gaussian curves to numeric data. Install or remove files in Writing tools → Research tools.",
    algebra: bool => "Differentiate, integrate, solve or transform an expression locally. Install or remove files in Writing tools → Research tools.",
    diagrams: bool => "Draw Mermaid and DOT diagrams locally. Install or remove files in Writing tools → Research tools.",
    crystals: bool => "Draw a unit cell and calculate powder diffraction peaks from a CIF. Install or remove files in Writing tools → Research tools.",
    spectra: bool => "Plot IR, Raman and NMR spectra from JCAMP-DX or XY data. Install or remove files in Writing tools → Research tools.",
    rdkit: bool => "Enable local RDKit drawings and molecular properties. Download or remove the optional files in Writing tools → Chemistry → RDKit.",
    chemistry: bool => "Offer SMILES snippets and import typed-smiles when you type a chemistry function in a trusted Typst file.",
    lists: bool => "Continue a Typst list when you press Enter.",
    profile: bool => "Offer timing analysis for slow compilations.",
});

section!(VezPanelSettings, "vez.panel", {
    enabled: bool => "Show the writing panel in the Typst preview.",
    headings: bool => "Navigate to sections from the writing panel.",
    labels: bool => "List labeled figures, tables and equations in the writing panel.",
    citations: bool => "Find and insert bibliography references in the writing panel.",
    symbols: bool => "Find and insert symbols in the writing panel.",
});

section!(VezCheckSettings, "vez.checks", {
    missing_fonts: bool => "Report unavailable fonts in the document summary.",
    unused: bool => "Check for labels that the document never references.",
    uncited: bool => "Check for bibliography entries without citations.",
    broken: bool => "Check for references with missing targets.",
    todos: bool => "Find TODOs and unfinished passages when checking a document.",
    units: bool => "Check for inconsistent spacing between numbers and units.",
    layout: bool => "Include PDF layout issues in the document check.",
});

impl VezSettings {
    // Keys used by existing editor integrations and pre-JSON preferences.
    pub fn writing_switch(&mut self, key: &str) -> Option<&mut Option<bool>> {
        Some(match key {
            "auto-root" => &mut self.preview.get_or_insert_default().auto_root,
            "status" => &mut self.status.get_or_insert_default().enabled,
            "compile-state" => &mut self.status.get_or_insert_default().compile_state,
            "characters" => &mut self.status.get_or_insert_default().characters,
            "words" => &mut self.status.get_or_insert_default().words,
            "pages" => &mut self.status.get_or_insert_default().pages,
            "source-name" => &mut self.status.get_or_insert_default().source_name,
            "panel" => &mut self.panel.get_or_insert_default().enabled,
            "headings" => &mut self.panel.get_or_insert_default().headings,
            "labels" => &mut self.panel.get_or_insert_default().labels,
            "citations" => &mut self.panel.get_or_insert_default().citations,
            "symbols" => &mut self.panel.get_or_insert_default().symbols,
            "missing-fonts" => &mut self.checks.get_or_insert_default().missing_fonts,
            "template" => &mut self.writing.get_or_insert_default().template,
            "paste-project" => &mut self.writing.get_or_insert_default().paste_project,
            "drag-contents" => &mut self.writing.get_or_insert_default().drag_contents,
            "paste-tables" => &mut self.writing.get_or_insert_default().paste_tables,
            "paste" => &mut self.writing.get_or_insert_default().paste,
            "drop" => &mut self.writing.get_or_insert_default().drop_files,
            "comments" => &mut self.writing.get_or_insert_default().comments,
            "plots" => &mut self.writing.get_or_insert_default().plots,
            "regression" => &mut self.writing.get_or_insert_default().regression,
            "algebra" => &mut self.writing.get_or_insert_default().algebra,
            "diagrams" => &mut self.writing.get_or_insert_default().diagrams,
            "crystals" => &mut self.writing.get_or_insert_default().crystals,
            "spectra" => &mut self.writing.get_or_insert_default().spectra,
            "rdkit" => &mut self.writing.get_or_insert_default().rdkit,
            "chemistry" => &mut self.writing.get_or_insert_default().chemistry,
            "lists" => &mut self.writing.get_or_insert_default().lists,
            "context-export" => &mut self.pdf.get_or_insert_default().context_export,
            "unused" => &mut self.checks.get_or_insert_default().unused,
            "uncited" => &mut self.checks.get_or_insert_default().uncited,
            "broken" => &mut self.checks.get_or_insert_default().broken,
            "todos" => &mut self.checks.get_or_insert_default().todos,
            "units" => &mut self.checks.get_or_insert_default().units,
            "layout" => &mut self.checks.get_or_insert_default().layout,
            "profile" => &mut self.writing.get_or_insert_default().profile,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ParseStatus, fallible_options::parse_json};
    use serde_json::json;

    #[test]
    fn warn_per_key_and_keep_valid_siblings() {
        let (data, status) = parse_json::<VezSettings>(
            r#"{
            "preview":{"source_double_click":"jump","follow":"no","dark":true,"followw":true},
            "writing":{"image_folder":"../escape","lists":false},
            "pdf":{"after_pdf":"print","separate_window":true},
            "checks":42
        }"#,
        );
        let ParseStatus::Failed { error } = status else {
            panic!("missing warning")
        };
        for expected in [
            "vez.preview.source_double_click",
            "reveal_once",
            "vez.preview.follow: expected true or false",
            "vez.preview.followw: unknown setting",
            "vez.writing.image_folder",
            "vez.pdf.after_pdf",
            "vez.checks: expected an object",
        ] {
            assert!(error.contains(expected), "{error}");
        }
        assert_eq!(
            serde_json::to_value(data.unwrap()).unwrap(),
            json!({
                "preview":{"dark":true},"writing":{"lists":false},"pdf":{"separate_window":true}
            })
        );
    }

    #[test]
    fn continuous_follow_keeps_individual_preferences() {
        let (parsed, _) = parse_json::<VezSettings>(
            r#"{"preview":{"always_follow":true,"follow":false,"click_only":true,"pause_on_scroll":false}}"#,
        );
        let mut settings = parsed.unwrap();
        let preview = settings.preview.as_mut().unwrap();
        assert_eq!(preview.always_follow, Some(true));
        preview.always_follow = None;
        assert_eq!(
            serde_json::to_value(settings).unwrap(),
            json!({"preview":{"follow":false,"click_only":true,"pause_on_scroll":false}})
        );
    }

    #[test]
    fn json_completion_includes_help_and_supported_values() {
        let schema = serde_json::to_value(schemars::schema_for!(VezPreviewSettings)).unwrap();
        let property = &schema["properties"]["source_double_click"];
        assert!(
            property["description"]
                .as_str()
                .unwrap()
                .contains("reveal_once")
        );
        assert!(schema.to_string().contains("resume_follow"));
        assert_eq!(VezPreviewSettings::help("dark").0, "vez.preview.dark");
    }

    #[test]
    fn clearing_a_warning_does_not_add_defaults() {
        let (data, status) =
            parse_json::<VezSettings>(r#"{"preview":{"source_double_click":"reveal_once"}}"#);
        assert!(matches!(status, ParseStatus::Success));
        assert_eq!(
            serde_json::to_value(data.unwrap()).unwrap(),
            json!({"preview":{"source_double_click":"reveal_once"}})
        );
        assert_eq!(
            serde_json::to_value(VezSettings::default()).unwrap(),
            json!({})
        );
    }
}
