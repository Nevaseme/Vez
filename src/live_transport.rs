// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

pub(in super::super) async fn connect(
    port: u16,
) -> Result<async_tungstenite::WebSocketStream<smol::net::TcpStream>> {
    let tcp = smol::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    tcp.set_nodelay(true)?;
    Ok(
        async_tungstenite::client_async(format!("ws://127.0.0.1:{port}/"), tcp)
            .await?
            .0,
    )
}

pub(super) enum Lookup {
    Click {
        index: usize,
        x: f32,
        y: f32,
        hit: Arc<OnceLock<delta::Click>>,
    },
    Cover {
        id: Instant,
        hint: delta::CoverHint,
    },
    Cell {
        id: Instant,
        page: usize,
        other: Option<usize>,
        explicit: bool,
        hint: delta::CellHint,
    },
}

pub(super) enum Update {
    Changed(Option<Pending>, Option<usize>, bool, Option<Arc<Sheet>>),
    Unchanged,
    Jump(Option<(usize, f32, f32)>, Option<Arc<Sheet>>),
    Located(Instant, Option<(usize, f32, f32)>),
}

// Read the socket off the window thread. Once Tinymist has compiled an edit,
// the first visible page can start exporting while GPUI is still handling
// input. Keep at most one prepared job. No polling or additional LSP session.
pub(super) async fn watch(
    port: u16,
    requests: smol::channel::Receiver<Lookup>,
    reading_page: Arc<AtomicUsize>,
    updates: smol::channel::Sender<Update>,
    idle: Arc<Mutex<Option<RenderJob>>>,
    executor: gpui::BackgroundExecutor,
) {
    use async_tungstenite::tungstenite::Message;
    use futures::{FutureExt as _, StreamExt as _};

    for attempt in 0..4 {
        if attempt > 0 {
            executor.timer(Duration::from_millis(250 * attempt)).await;
        }
        let result: Result<()> = async {
            let mut socket = connect(port).await?;
            let mut store = delta::Store::default();
            let mut last_resync: Option<Instant> = None;
            let mut missing_page = None;
            socket.send(Message::Text("current".into())).await?;
            loop {
                let incoming = futures::select_biased! {
                    request = requests.recv().fuse() => {
                        let Ok(request) = request else { return Ok(()) };
                        // Scrolled / prefetched pages may have only pixels on
                        // the UI thread. Resolve text from the socket's existing
                        // document before a showDocument reply can arrive.
                        match request {
                            Lookup::Click { index, x, y, hit } => {
                                let sheet = store.page(index);
                                let context = sheet.as_ref().map(|s| s.nearby(x, y)).unwrap_or_default();
                                if sheet.is_some() && context.words.is_empty() {
                                    continue;
                                }
                                let _ = hit.set(context);
                                let pos = json!({"page_no":index+1,"x":x,"y":y});
                                socket.send(Message::Text(format!("src-point {pos}").into())).await?;
                            }
                            Lookup::Cover { id, hint } => {
                                let found = store.find_cover(&hint);
                                if updates.send(Update::Located(id, found)).await.is_err() { return Ok(()) }
                            }
                            Lookup::Cell { id, page, other, hint, explicit } => {
                                let found=if explicit {
                                    store.find_cell(&hint)
                                } else {
                                    let current=store.page(page);
                                    let adjacent=other.and_then(|i|store.page(i));
                                    Sheet::unique_cell(current.iter().chain(&adjacent).map(Arc::as_ref),&hint)
                                };
                                if updates.send(Update::Located(id, found)).await.is_err() { return Ok(()) }
                            }
                        }
                        continue;
                    }
                    incoming = socket.next().fuse() => incoming,
                };
                let data = incoming.context("Preview disconnected")??;
                ensure!(!data.is_close(), "Preview closed");
                let raw = data.into_data();
                let mut resync = false;
                let update = if raw.starts_with(b"diff-v1,") || raw.starts_with(b"new,") {
                    // Merge every message in order, including retirements on a cursor-only frame.
                    if let Some(index) = idle
                        .try_lock()
                        .ok()
                        .and_then(|slot| slot.as_ref().map(|j| j.target.index))
                    {
                        store.focus = index;
                    }
                    let resume = store.resume_jump(&raw);
                    if store.apply(&raw) {
                        Update::Unchanged
                    } else if let Some(pos) = resume {
                        // Only the index window changed. Keep the rendered pages.
                        Update::Jump(Some(pos), store.page(pos.0))
                    } else {
                        let job = idle.try_lock().ok().and_then(|mut slot| slot.take());
                        let preferred = store.history.preferred();
                        let eager =
                            job.filter(|job| preferred.is_none_or(|i| i == job.target.index));
                        let index = preferred
                            .or_else(|| eager.as_ref().map(|job| job.target.index))
                            .unwrap_or(store.focus);
                        let sheet = store.page(index);
                        // After moving outside a large document's retained pages,
                        // request a full state once on the first local edit. Scrolls
                        // alone never cause a document download.
                        if sheet.is_some() && missing_page == Some(index) {
                            missing_page = None;
                        }
                        if sheet.is_none()
                            && store.sparse
                            && eager.is_some()
                            && preferred == Some(index)
                            && raw.starts_with(b"diff-v1,")
                            && missing_page != Some(index)
                            && last_resync.is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
                        {
                            store.focus = index;
                            missing_page = Some(index);
                            resync = true;
                        }
                        Update::Changed(
                            eager.map(|mut job| {
                                job.target.revision += 1;
                                job.sheet = sheet.clone();
                                job.start(&executor)
                            }),
                            preferred,
                            store.history.only_one(),
                            sheet,
                        )
                    }
                } else if raw.starts_with(b"jump,") {
                    let pos = pages::parse_jump(&raw, reading_page.load(Ordering::Relaxed));
                    match store.jump(pos, Instant::now()) {
                        delta::Jump::Ready(sheet) => Update::Jump(pos, sheet),
                        delta::Jump::Pending => continue,
                        delta::Jump::Request => {
                            drop(raw);
                            socket.send(Message::Text("current".into())).await?;
                            last_resync = Some(Instant::now());
                            continue;
                        }
                    }
                } else {
                    continue;
                };
                drop(raw);
                if updates.send(update).await.is_err() {
                    return Ok(());
                }
                if resync {
                    // Never hold up the current SVG render for a future edit.
                    socket.send(Message::Text("current".into())).await?;
                    last_resync = Some(Instant::now());
                }
            }
        }
        .await;
        if result.is_ok() || requests.is_closed() {
            return;
        }
        log::debug!("Typst preview socket: {:?}", result.err());
    }
}
