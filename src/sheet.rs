// SPDX-License-Identifier: GPL-3.0-or-later
//! Platform clipboard probes. The host decides whether to offer a table paste.
const HTML_LIMIT: usize = 128 * 1024;

fn sheet_html(bytes: &[u8]) -> bool {
    let bytes = &bytes[..bytes.len().min(HTML_LIMIT)];
    bytes.windows(6).any(|s| s.eq_ignore_ascii_case(b"<table"))
        && [
            b"data-sheets-".as_slice(),
            b"google-sheets-html-origin",
            b"urn:schemas-microsoft-com:office:excel",
            b"mso-number-format",
            b"libreoffice",
        ]
        .iter()
        .any(|tag| {
            bytes
                .windows(tag.len())
                .any(|s| s.eq_ignore_ascii_case(tag))
        })
}

#[cfg(target_os = "windows")]
pub fn from_sheet() -> bool {
    use std::ffi::c_void;
    type Handle = *mut c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
        fn IsClipboardFormatAvailable(format: u32) -> i32;
        fn OpenClipboard(hwnd: Handle) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(format: u32) -> Handle;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalLock(mem: Handle) -> *const u8;
        fn GlobalUnlock(mem: Handle) -> i32;
        fn GlobalSize(mem: Handle) -> usize;
    }
    // SAFETY: only read a bounded prefix while the clipboard is open and the
    // HGLOBAL locked. No bytes or pointers escape, and ownership stays with Windows.
    unsafe {
        static FORMATS: std::sync::OnceLock<[u32; 4]> = std::sync::OnceLock::new();
        let formats = FORMATS.get_or_init(|| {
            ["Biff8", "Biff12", "XML Spreadsheet", "HTML Format"].map(|name| {
                RegisterClipboardFormatW(
                    name.encode_utf16().chain([0]).collect::<Vec<_>>().as_ptr(),
                )
            })
        });
        if formats[..3]
            .iter()
            .any(|&id| id != 0 && IsClipboardFormatAvailable(id) != 0)
        {
            return true;
        }
        let html = formats[3];
        if html == 0
            || IsClipboardFormatAvailable(html) == 0
            || OpenClipboard(std::ptr::null_mut()) == 0
        {
            return false;
        }
        let handle = GetClipboardData(html);
        let mut ok = false;
        if !handle.is_null() {
            let len = GlobalSize(handle).min(HTML_LIMIT);
            let p = GlobalLock(handle);
            if !p.is_null() {
                ok = sheet_html(std::slice::from_raw_parts(p, len));
                GlobalUnlock(handle);
            }
        }
        CloseClipboard();
        ok
    }
}

#[cfg(target_os = "macos")]
pub fn from_sheet() -> bool {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeHTML};
    let pasteboard = NSPasteboard::generalPasteboard();
    // SAFETY: AppKit exports this immutable type identifier. The returned
    // NSData is retained throughout the read and no mutable alias escapes.
    let Some(data) = pasteboard.dataForType(unsafe { NSPasteboardTypeHTML }) else {
        return false;
    };
    sheet_html(unsafe { data.as_bytes_unchecked() })
}

#[cfg(target_os = "linux")]
#[path = "sheet_linux.rs"]
mod sheet_linux;
#[cfg(target_os = "linux")]
pub fn from_sheet() -> bool {
    sheet_linux::from_sheet()
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
pub fn from_sheet() -> bool {
    false
}

#[test]
fn bounded_spreadsheet_detection() {
    assert!(sheet_html(b"<TABLE><td data-sheets-value=>"));
    let mut html = vec![b' '; HTML_LIMIT];
    html.extend_from_slice(b"<table>LibreOffice");
    assert!(!sheet_html(&html));
    assert!(sheet_html(b"<html>LibreOffice<TABLE>"));
    assert!(!sheet_html(b"<table><td>code</td></table>"));
}
