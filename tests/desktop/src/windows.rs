// SPDX-License-Identifier: GPL-3.0-or-later
//! Operate only on the test window selected on this session's private desktop.
use crate::session::{Session, check, wide};
use std::{
    io::{self, Result},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{ClientToScreen, ScreenToClient},
    System::StationsAndDesktops::EnumDesktopWindows,
    UI::{
        Input::KeyboardAndMouse::{IsWindowEnabled, MapVirtualKeyW},
        WindowsAndMessaging::*,
    },
};

fn owner(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(window, &mut pid);
    }
    pid
}

fn title(window: HWND) -> String {
    let mut text = [0u16; 240];
    let count = unsafe { GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32) };
    String::from_utf16_lossy(&text[..count as usize])
}

unsafe extern "system" fn collect(window: HWND, context: isize) -> i32 {
    // SAFETY: each synchronous enumeration below supplies a live Vec<HWND>.
    unsafe {
        if IsWindowVisible(window) != 0 {
            (*(context as *mut Vec<HWND>)).push(window);
        }
    }
    1
}

fn post(window: HWND, msg: u32, wparam: usize, lparam: isize) -> Result<()> {
    // Messages contain integer coordinates and keys only, no borrowed pointers.
    check(unsafe { PostMessageW(window, msg, wparam, lparam) })
}

fn coords(x: i32, y: i32) -> isize {
    ((y << 16) | (x & 0xffff)) as isize
}

impl Session {
    fn windows(&self) -> Vec<HWND> {
        let mut windows = Vec::<HWND>::new();
        unsafe {
            EnumDesktopWindows(
                self.desktop,
                Some(collect),
                (&mut windows as *mut Vec<HWND>) as isize,
            );
        }
        windows
    }

    pub fn find(&mut self, pattern: &str, launched: bool) -> usize {
        self.window = self
            .windows()
            .into_iter()
            .find(|&h| (launched || owner(h) == self.pid) && title(h).contains(pattern))
            .unwrap_or(null_mut());
        self.window as usize
    }

    pub fn titles(&self) -> String {
        self.windows()
            .into_iter()
            .map(title)
            .collect::<Vec<_>>()
            .join(" | ")
    }

    pub fn editor_windows(&self) -> Vec<usize> {
        self.windows()
            .into_iter()
            .filter(|&h| owner(h) == self.pid && !title(h).is_empty())
            .map(|h| h as usize)
            .collect()
    }

    pub fn select(&mut self, handle: usize) -> Result<()> {
        if !self.editor_windows().contains(&handle) {
            return Err(io::Error::other(
                "The requested test window is not available",
            ));
        }
        self.window = handle as HWND;
        Ok(())
    }

    pub fn selected(&self) -> Result<HWND> {
        if self.window.is_null() || !self.windows().contains(&self.window) {
            return Err(io::Error::other("The selected test window closed"));
        }
        Ok(self.window)
    }

    pub fn popup(&self) -> Result<HWND> {
        let window = self.selected()?;
        let popup = unsafe { GetLastActivePopup(window) };
        if popup != window
            && unsafe { IsWindowEnabled(window) } == 0
            && self.windows().contains(&popup)
        {
            Ok(popup)
        } else {
            Ok(null_mut())
        }
    }

    pub fn close(&self, handle: usize) -> Result<()> {
        if handle == 0 || self.popup()? as usize != handle {
            return Err(io::Error::other("Not a popup of the test editor"));
        }
        post(handle as HWND, WM_CLOSE, 0, 0)
    }

    pub fn button(&self, button: usize) -> Result<()> {
        let handle = button as HWND;
        if button == 0 || owner(handle) != self.pid {
            return Err(io::Error::other("Not a prompt from the test editor"));
        }
        post(handle, BM_CLICK, 0, 0)
    }

    pub fn choose(&self, file: &str) -> Result<bool> {
        let dialog = self.popup()?;
        if dialog.is_null() || owner(dialog) != self.pid {
            return Ok(false);
        }
        let mut children = Vec::<HWND>::new();
        unsafe {
            EnumChildWindows(
                dialog,
                Some(collect),
                (&mut children as *mut Vec<HWND>) as isize,
            );
        }
        let mut edit = null_mut();
        let mut ok = null_mut();
        for h in children {
            let mut class = [0u16; 100];
            let count = unsafe { GetClassNameW(h, class.as_mut_ptr(), class.len() as i32) };
            let class = String::from_utf16_lossy(&class[..count as usize]);
            match (class.as_str(), unsafe { GetDlgCtrlID(h) }) {
                ("Edit", 1148 | 1001) => edit = h,
                ("Button", 1) => ok = h,
                _ => {}
            }
        }
        if edit.is_null() || ok.is_null() {
            return Ok(false);
        }
        let path = wide(file);
        let mut answer = 0;
        // WM_SETTEXT is marshalled synchronously by Windows. Bound the wait
        // in case the file picker disappears between discovery and selection.
        let sent = unsafe {
            SendMessageTimeoutW(
                edit,
                WM_SETTEXT,
                0,
                path.as_ptr() as isize,
                SMTO_ABORTIFHUNG,
                1500,
                &mut answer,
            )
        };
        if sent == 0 || answer == 0 {
            return Ok(false);
        }
        self.button(ok as usize)?;
        Ok(true)
    }

    pub fn resize(&self, width: i32, height: i32) -> Result<()> {
        let window = self.selected()?;
        check(unsafe {
            SetWindowPos(
                window,
                null_mut(),
                0,
                0,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        })
    }

    pub fn key(&self, code: u32) -> Result<()> {
        let window = self.selected()?;
        let scan = unsafe { MapVirtualKeyW(code, 0) } << 16;
        post(window, WM_KEYDOWN, code as usize, (scan | 1) as isize)?;
        post(
            window,
            WM_KEYUP,
            code as usize,
            (scan | 0xc0000001) as i32 as isize,
        )
    }

    pub fn size(&self, client: bool) -> Result<[i32; 2]> {
        let window = self.selected()?;
        let mut rect = RECT::default();
        check(unsafe {
            if client {
                GetClientRect(window, &mut rect)
            } else {
                GetWindowRect(window, &mut rect)
            }
        })?;
        Ok([rect.right - rect.left, rect.bottom - rect.top])
    }

    pub fn bounds(&self) -> Result<serde_json::Value> {
        let window = self.selected()?;
        let mut rect = RECT::default();
        check(unsafe { GetWindowRect(window, &mut rect) })?;
        Ok(serde_json::json!({"Top":rect.top,"Height":rect.bottom-rect.top}))
    }

    pub fn bottom(&self) -> Result<i32> {
        let mut point = POINT {
            x: 0,
            y: self.size(true)?[1],
        };
        check(unsafe { ClientToScreen(self.window, &mut point) })?;
        Ok(point.y)
    }

    pub fn mouse(&self, x: i32, y: i32, scroll: Option<i32>) -> Result<()> {
        let window = self.selected()?;
        let mut point = POINT { x, y };
        check(unsafe { ScreenToClient(window, &mut point) })?;
        let pos = coords(point.x, point.y);
        post(window, WM_MOUSEMOVE, 0, pos)?;
        if let Some(delta) = scroll {
            post(
                window,
                WM_MOUSEWHEEL,
                ((-360 * delta.signum()) << 16) as usize,
                coords(x, y),
            )
        } else {
            post(window, WM_LBUTTONDOWN, 1, pos)?;
            post(window, WM_LBUTTONUP, 0, pos)
        }
    }
}
