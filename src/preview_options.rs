// SPDX-License-Identifier: GPL-3.0-or-later
use std::path::Path;
#[cfg(test)]
use std::{fs, io};

#[derive(Clone, Copy)]
pub enum Feature {
    JapaneseUi,
    DarkPreview,
    EditPdf,
    Draft,
    LowRam,
    ClickOnly,
    PauseOnScroll,
    AlwaysFollow,
    Follow,
    CursorRing,
    SaveOnly,
    Partial,
    Statistics,
    PdfWindow,
}

impl Feature {
    pub fn marker(self) -> &'static str {
        match self {
            Self::JapaneseUi => "ui-ja.on",
            Self::DarkPreview => "dark-preview.on",
            Self::EditPdf => "edit-pdf.on",
            Self::Draft => "draft.off",
            Self::LowRam => "low-ram.off",
            Self::AlwaysFollow => "always-follow",
            Self::PauseOnScroll => "pause-on-scroll",
            Self::ClickOnly => "click-only.on",
            Self::Follow => "follow.off",
            Self::CursorRing => "cursor.off",
            Self::SaveOnly => "save-only.on",
            Self::Partial => "partial.off",
            Self::Statistics => "statistics.on",
            Self::PdfWindow => "pdf-window.on",
        }
    }

    // Previous releases only recorded opt-outs. Neither an absent marker
    // nor a legacy edit-pdf.off grants permission to edit the source.
    pub fn default_on(self) -> bool {
        !matches!(
            self,
            Self::JapaneseUi
                | Self::DarkPreview
                | Self::EditPdf
                | Self::AlwaysFollow
                | Self::ClickOnly
                | Self::SaveOnly
                | Self::Statistics
                | Self::PdfWindow
        )
    }

    pub fn enabled(self, dir: Option<&Path>) -> bool {
        self.default_on() != dir.is_some_and(|d| d.join(self.marker()).is_file())
    }

    #[cfg(test)]
    pub fn save(self, dir: &Path, enabled: bool) -> io::Result<()> {
        let file = dir.join(self.marker());
        if enabled == self.default_on() {
            return match fs::remove_file(file) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            };
        }
        fs::create_dir_all(dir)?;
        fs::write(file, b"")
    }
}

pub fn pdf_in_window(default_window: bool, alternate: bool) -> bool {
    default_window != alternate
}

#[cfg(test)]
mod tests {
    use super::{Feature::*, *};

    #[test]
    fn pdf_shortcut_reverses_preference_without_changing_it() {
        let dir = std::env::temp_dir().join(format!("vez-reader-{}", std::process::id()));
        assert!(!PdfWindow.enabled(None));
        for window in [false, true, false] {
            PdfWindow.save(&dir, window).unwrap();
            let default = PdfWindow.enabled(Some(&dir));
            assert_eq!(pdf_in_window(default, false), window);
            assert_eq!(pdf_in_window(default, true), !window);
            assert_eq!(PdfWindow.enabled(Some(&dir)), window);
        }
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn cursor_and_refresh_settings_are_independent() {
        let dir = std::env::temp_dir().join(format!("vez-scroll-{}", std::process::id()));
        assert!(Follow.enabled(None) && CursorRing.enabled(None) && Partial.enabled(None));
        assert!(!AlwaysFollow.enabled(None) && !ClickOnly.enabled(None) && !SaveOnly.enabled(None));
        ClickOnly.save(&dir, true).unwrap();
        CursorRing.save(&dir, false).unwrap();
        SaveOnly.save(&dir, true).unwrap();
        let read = |f: Feature| f.enabled(Some(&dir));
        assert!(
            read(Follow) && read(ClickOnly) && read(SaveOnly) && !read(CursorRing) && read(Partial)
        );
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn japanese_ui_does_not_change_setup_language_or_other_preferences() {
        let dir = std::env::temp_dir().join(format!("vez-japanese-{}", std::process::id()));
        assert!(!JapaneseUi.enabled(None));
        JapaneseUi.save(&dir, true).unwrap();
        assert!(JapaneseUi.enabled(Some(&dir)));
        assert!(!DarkPreview.enabled(Some(&dir)));
        JapaneseUi.save(&dir, false).unwrap();
        assert!(!JapaneseUi.enabled(Some(&dir)));
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn dark_preview_is_opt_in_and_independent_of_pdf_modes() {
        let dir = std::env::temp_dir().join(format!("zed-typst-dark-{}", std::process::id()));
        assert!(!DarkPreview.enabled(None));
        DarkPreview.save(&dir, true).unwrap();
        assert!(DarkPreview.enabled(Some(&dir)));
        assert!(!EditPdf.enabled(Some(&dir)));
        assert!(Draft.enabled(Some(&dir)));
        DarkPreview.save(&dir, false).unwrap();
        assert!(!DarkPreview.enabled(Some(&dir)));
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn edit_requires_opt_in_and_other_modes_keep_their_preferences() {
        let dir = std::env::temp_dir().join(format!("zed-typst-options-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let read = || [EditPdf, Draft, LowRam].map(|f| f.enabled(Some(&dir)));
        assert!(!EditPdf.enabled(None));
        assert_eq!(read(), [false, true, true]);
        fs::write(dir.join("edit-pdf.off"), b"legacy").unwrap();
        fs::write(dir.join("low-ram.off"), b"").unwrap();
        assert_eq!(read(), [false, true, false]);
        EditPdf.save(&dir, true).unwrap();
        assert_eq!(read(), [true, true, false]);
        Draft.save(&dir, false).unwrap();
        EditPdf.save(&dir, false).unwrap();
        assert_eq!(read(), [false, false, false]);
        Draft.save(&dir, true).unwrap();
        LowRam.save(&dir, true).unwrap();
        assert_eq!(read(), [false, true, true]);
        fs::remove_file(dir.join("edit-pdf.off")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
