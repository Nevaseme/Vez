// SPDX-License-Identifier: GPL-3.0-or-later
//! Read the HTML flavor only for a potential spreadsheet paste. A slow or
//! absent clipboard owner must leave the editor's regular paste path intact.
use super::{HTML_LIMIT, sheet_html};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_millis(40);

fn wayland() -> Option<bool> {
    use smol::io::AsyncReadExt as _;
    use wl_clipboard_rs::paste::{ClipboardType, MimeType, Seat, get_contents};
    std::env::var_os("WAYLAND_DISPLAY")?;
    let (pipe, _) = get_contents(
        ClipboardType::Regular,
        Seat::Unspecified,
        MimeType::Specific("text/html"),
    )
    .ok()?;
    let reader = smol::Async::new(pipe).ok()?;
    let mut input = reader.take(HTML_LIMIT as u64);
    smol::block_on(smol::future::or(
        async {
            let mut bytes = Vec::new();
            input.read_to_end(&mut bytes).await.ok()?;
            Some(sheet_html(&bytes))
        },
        async {
            smol::Timer::after(TIMEOUT).await;
            None
        },
    ))
}

fn x11() -> Option<bool> {
    use x11rb::{
        COPY_DEPTH_FROM_PARENT, CURRENT_TIME,
        connection::Connection,
        protocol::{
            Event,
            xproto::{AtomEnum, ConnectionExt, CreateWindowAux, EventMask, Property, WindowClass},
        },
    };
    std::env::var_os("DISPLAY")?;
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    let window = connection.generate_id().ok()?;
    connection
        .create_window(
            COPY_DEPTH_FROM_PARENT,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )
        .ok()?;
    let atom = |name: &[u8]| {
        connection
            .intern_atom(true, name)
            .ok()?
            .reply()
            .ok()
            .map(|r| r.atom)
            .filter(|&a| a != 0)
    };
    let clipboard = atom(b"CLIPBOARD")?;
    let html = atom(b"text/html")?;
    let property = u32::from(AtomEnum::PRIMARY);
    connection
        .convert_selection(window, clipboard, html, property, CURRENT_TIME)
        .ok()?;
    connection.flush().ok()?;
    let deadline = Instant::now() + TIMEOUT;
    let mut incremental = false;
    let mut bytes = Vec::new();
    while Instant::now() < deadline {
        match connection.poll_for_event().ok()? {
            Some(Event::SelectionNotify(e)) if e.requestor == window && e.target == html => {
                if e.property != property {
                    return None;
                }
            }
            Some(Event::PropertyNotify(e))
                if incremental
                    && e.window == window
                    && e.atom == property
                    && e.state == Property::NEW_VALUE => {}
            Some(_) => continue,
            None => {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
        }
        let left = HTML_LIMIT - bytes.len();
        let reply = connection
            .get_property(
                true,
                window,
                property,
                AtomEnum::ANY,
                0,
                left.div_ceil(4) as u32,
            )
            .ok()?
            .reply()
            .ok()?;
        if !incremental && reply.format == 32 && Some(reply.type_) == atom(b"INCR") {
            incremental = true;
            continue;
        }
        if reply.type_ != html || reply.format != 8 {
            return None;
        }
        bytes.extend_from_slice(&reply.value[..left.min(reply.value.len())]);
        if !incremental || reply.value.is_empty() || bytes.len() == HTML_LIMIT {
            return Some(sheet_html(&bytes));
        }
    }
    None
}

pub fn from_sheet() -> bool {
    use std::sync::atomic::{AtomicBool, Ordering};
    // The GPUI hook is synchronous. Bound both its latency and the number of
    // outstanding connections, even if an external clipboard owner stalls.
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::AcqRel) {
        return false;
    }
    let probe = smol::unblock(|| {
        let result = wayland().or_else(x11).unwrap_or(false);
        BUSY.store(false, Ordering::Release);
        result
    });
    smol::block_on(smol::future::or(probe, async {
        smol::Timer::after(TIMEOUT).await;
        false
    }))
}
