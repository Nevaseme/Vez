// SPDX-License-Identifier: GPL-3.0-or-later
//! Keep Tinymist's preview session for source mapping and change notifications.
//! Verified glyphs may be laid out directly from the socket between exports.
use super::live_pages::delta::{self, Anchor, Hint, Sheet};
use super::live_pages::{self as pages, Layout, MAX_CACHE, MAX_PAGES};
use super::*;
use gpui::{MouseButton, Point, RenderImage, point, size};
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock, Weak, atomic::AtomicUsize};

include!("native_pdf.rs");
include!("arrange.rs");

type Strips = Vec<pages::Strip<Arc<RenderImage>>>;
type Rendered = (
    usize,
    u64,
    Option<(pages::PageSize, Strips)>,
    Option<Arc<pages::Scene>>,
    Option<Paper>,
);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    dark: bool,
    index: usize,
    width: u32,
    revision: u64,
}

// A save-only socket does not constrain exportSvg, which always sees dirty
// buffers. Only ask for a saved copy if a missing page actually needs pixels.
#[derive(Clone)]
struct SavedSource {
    base: PathBuf,
    options: Value,
    file: Arc<smol::lock::Mutex<Option<Arc<saved_preview::Output>>>>,
}

struct RenderJob {
    pdf_rows: Option<std::ops::Range<usize>>,
    saved_source: Option<SavedSource>,
    target: Target,
    path: PathBuf,
    server: Option<Weak<LanguageServer>>,
    saved_pdf: Option<PdfWorker>,
    sheet: Option<Arc<Sheet>>,
    verify: bool,
    previous: Option<(u64, Option<Arc<pages::Scene>>, Strips)>,
}

impl RenderJob {
    fn start(self, executor: &gpui::BackgroundExecutor) -> Pending {
        let start = Instant::now();
        Pending {
            target: self.target,
            start,
            task: executor.spawn(self.run(start)),
        }
    }
    async fn run(self, start: Instant) -> Result<Rendered> {
        let Self {
            target: Target {
                index, width, dark, ..
            },
            previous,
            saved_source,
            sheet,
            verify,
            saved_pdf,
            pdf_rows,
            server,
            path,
        } = self;
        if let Some(saved) = saved_source {
            // Requests for the same saved revision share a single compile.
            // Release the lock before reading. The Arc keeps the file alive.
            let file = {
                let mut slot = saved.file.lock().await;
                if let Some(file) = slot.as_ref() {
                    file.clone()
                } else {
                    let file = saved_preview::pdf(&preview_platform::tinymist()?, &saved.base, &path, &saved.options).await?;
                    *slot = Some(file.clone());
                    file
                }
            };
            return saved_page(
                saved_pdf.context("Missing PDF worker")?,
                file.path.clone(),
                index,
                width,
                dark,
                pdf_rows,
            )
            .await;
        }
        let Some(server) = server else {
            return saved_page(
                saved_pdf.context("Missing PDF worker")?,
                path,
                index,
                width,
                dark,
                pdf_rows,
            )
            .await;
        };
        let server = server.upgrade().context("Tinymist stopped")?;
        let prior = previous.as_ref().and_then(|(_, scene, _)| scene.as_deref());
        let direct = sheet
            .as_ref()
            .filter(|_| !verify)
            .and_then(|s| Some((s.total, s.patch(prior?, width)?)));
        let (total, hash, mut bitmap, raster_start) = if let Some((total, mut bitmap)) = direct {
            if dark {
                bitmap.darken(&[]);
            }
            log::trace!("Live socket patch page={}", index + 1);
            (total, 0, bitmap, start)
        } else {
            let mut value = command(
                &server,
                "tinymist.exportSvg",
                vec![
                    json!(path),
                    json!({"pages":[(index+1).to_string()]}),
                    json!({"write":false}),
                ],
            )
            .await?
            .context("No compiled document")?;
            let total = value["total_pages"]
                .as_u64()
                .context("Missing page count")? as usize;
            ensure!(total <= MAX_PAGES, "Too many pages");
            if index >= total {
                return anyhow::Ok((total, 0, None, None, None));
            }
            let item = &mut value["items"][0];
            ensure!(
                item["page"].as_u64() == Some(index as u64),
                "Unexpected page"
            );
            let Value::String(data) = item["data"].take() else {
                anyhow::bail!("Missing SVG")
            };
            use std::hash::{Hash, Hasher};
            let mut hasher = std::hash::DefaultHasher::new();
            data.hash(&mut hasher);
            let hash = hasher.finish();
            if previous.as_ref().is_some_and(|p| {
                p.0 == hash && !p.1.as_ref().is_some_and(|scene| scene.provisional)
            }) {
                return Ok((total, hash, None, previous.and_then(|p| p.1), None));
            }

            let raster_start = Instant::now();
            let mut bitmap = pages::render_page(&data, width, prior, dark)?;
            // Verification forces an export, not the loss of the mapping used
            // for the next edit. Pair it only with the same provisional frame.
            if let Some(scene) = &mut bitmap.scene {
                scene.sheet = sheet.filter(|s| {
                    s.total == total
                        && s.index == index
                        && (!verify
                            || prior
                                .and_then(|p| p.sheet.as_ref())
                                .is_some_and(|old| Arc::ptr_eq(s, old)))
                });
            }
            (total, hash, bitmap, raster_start)
        };
        let old = previous
            .as_ref()
            .map_or(&[][..], |(_, _, strips)| strips.as_slice());
        let mut fresh = 0usize;
        let image = bitmap.strips(
            old,
            |img| img.as_bytes(0),
            |w, h, data| {
                fresh += data.len();
                let buf = image::RgbaImage::from_raw(w, h, data).context("Invalid bitmap")?;
                Ok(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
            },
        )?;
        log::trace!(
            "Live raster page={} partial={} export={:.1}ms draw={:.1}ms patched={} strips={} new_bytes={}",
            index + 1,
            bitmap.reused,
            raster_start.duration_since(start).as_secs_f64() * 1000.,
            raster_start.elapsed().as_secs_f64() * 1000.,
            bitmap.patched,
            image.len(),
            fresh
        );
        if verify
            && fresh != 0
            && let Some(scene) = &mut bitmap.scene
        {
            scene.sheet = None;
        }
        // Different SVG can still produce identical pixels.
        let frame = (fresh != 0).then_some((bitmap.size, image));
        Ok((total, hash, frame, bitmap.scene.map(Arc::from), None))
    }
}

struct Pending {
    target: Target,
    start: Instant,
    task: Task<Result<Rendered>>,
}

struct Page {
    dark: bool,
    revision: u64,
    resolution: u32,
    hash: u64,
    scene: Option<Arc<pages::Scene>>,
    image: Strips,
    painted: Cell<bool>,
    provisional: bool,
    paper: Option<Paper>,
}

impl Page {
    fn bytes(&self) -> usize {
        self.image
            .iter()
            .map(|s| s.image.as_bytes(0).map_or(0, <[u8]>::len))
            .sum()
    }
    fn release(&self, next: Option<&Page>, cx: &mut App) {
        for strip in &self.image {
            if next.is_none_or(|p| {
                !p.image
                    .iter()
                    .any(|new| Arc::ptr_eq(&strip.image, &new.image))
            }) {
                cx.drop_image(strip.image.clone(), None);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct CursorTarget {
    point: (usize, f32, f32),
    mark: bool,
    center: bool,
}

pub(super) struct Live {
    origin: Option<(WeakEntity<Preview>, gpui::AnyWindowHandle)>,
    #[cfg(windows)]
    window: Option<gpui::AnyWindowHandle>,
    viewport: Bounds<Pixels>,
    dark: bool,
    scale: f32,
    layout: Layout,
    pages: BTreeMap<usize, Page>,
    preferred: Option<usize>,
    sheet: Option<Arc<Sheet>>,
    confirm: Option<(pages::PageBatch, Task<()>)>,
    hint: Option<Hint>,
    anchor: Option<Anchor>,
    probes: delta::Probes,
    revision: u64,
    rendering: Option<Task<()>>,
    batch: Option<(pages::PageBatch, Task<()>)>,
    prefetch: Option<Task<()>>,
    _socket: Option<Task<()>>,
    idle_page: Arc<Mutex<Option<RenderJob>>>,
    clicked: Option<Instant>,
    click_context: Option<RecentClick>,
    sender: smol::channel::Sender<Lookup>,
    reading_page: Arc<AtomicUsize>,
    cell_request: Option<Instant>,
    marker: pages::CursorMarker,
    session: Option<Session>,
    saved_source: Option<SavedSource>,
    output: Option<Arc<saved_preview::Output>>,
    source: PathBuf,
    visible: bool,
    ready: Cell<Option<smol::channel::Sender<()>>>,
    pub(super) navigation_id: u64,
    last_cursor: Option<(PathBuf, lsp::Position, u64)>,
    follow: bool,
    pending: Option<CursorTarget>,
    failure: Option<SharedString>,
    issue: Option<LiveIssue>,
    drag: Option<f32>,
    arrangement: Option<Box<Arrangement>>,
    reading: Reading,
    pdf: PdfWorker,
    restore_position: Option<pages::Bookmark>,
    history: pages::History,
    last_bar: Option<(usize, usize, u32, bool, bool, bool)>,
    reveal_until: Option<(Instant, CursorSync)>,
}

pub(super) async fn connect(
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

struct RecentClick {
    at: Instant,
    revision: u64,
    position: (usize, f32, f32),
    hit: Arc<OnceLock<delta::Click>>,
    handled: Cell<bool>,
}

enum Lookup {
    Click {
        index: usize,
        x: f32,
        y: f32,
        hit: Arc<OnceLock<delta::Click>>,
    },
    Cell {
        id: Instant,
        page: usize,
        other: Option<usize>,
        explicit: bool,
        hint: delta::CellHint,
    },
}

enum Update {
    Changed(Option<Pending>, Option<usize>, bool, Option<Arc<Sheet>>),
    Unchanged,
    Jump(Option<(usize, f32, f32)>, Option<Arc<Sheet>>),
    Cell(Instant, Option<(usize, f32, f32)>),
}

// Read the socket off the window thread. Once Tinymist has compiled an edit,
// the first visible page can start exporting while GPUI is still handling
// input. Keep at most one prepared job. No polling or additional LSP session.
async fn watch(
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
                            Lookup::Cell { id, page, other, hint, explicit } => {
                                let found=if explicit {
                                    store.find_cell(&hint)
                                } else {
                                    let current=store.page(page);
                                    let adjacent=other.and_then(|i|store.page(i));
                                    Sheet::unique_cell(current.iter().chain(&adjacent).map(Arc::as_ref),&hint)
                                };
                                if updates.send(Update::Cell(id, found)).await.is_err() { return Ok(()) }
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

impl Live {
    pub(super) fn new(
        session: Option<Session>,
        source: PathBuf,
        port: u16,
        ready: Option<smol::channel::Sender<()>>,
        follow: bool,
        origin: Option<(WeakEntity<Preview>, gpui::AnyWindowHandle)>,
        edit: Option<smol::channel::Sender<String>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (sender, receiver) = smol::channel::bounded::<Lookup>(8);
        let reading_page = Arc::new(AtomicUsize::new(0));
        let (updates, events) = smol::channel::bounded(4);
        let idle_page = Arc::new(Mutex::new(None));
        let task = session.as_ref().map(|_| {
            let worker = cx.background_spawn(watch(
                port,
                receiver,
                reading_page.clone(),
                updates,
                idle_page.clone(),
                cx.background_executor().clone(),
            ));
            cx.spawn(async move |this, cx| {
                let _worker = worker;
                while let Ok(update) = events.recv().await {
                    if this
                        .update(cx, |view, cx| view.receive(update, cx))
                        .is_err()
                    {
                        return;
                    }
                }
                this.update(cx, |view, cx| {
                    view.error("Tinymist disconnected. Refresh the preview.", cx);
                })
                .ok();
            })
        });
        cx.on_release(|v, cx| {
            for (_, p) in std::mem::take(&mut v.pages) {
                p.release(None, cx);
            }
        })
        .detach();
        cx.observe_global::<Features>(|view, cx| {
            if !cx.global::<Features>().cursor_ring {
                view.clear_marker(cx);
            }
            let dark = cx.global::<Features>().dark_preview;
            if view.dark != dark {
                view.dark = dark;
                view.set_idle_page(None);
                view.prefetch = None;
                view.batch = None;
                view.confirm = None;
                view.refresh(cx);
                cx.notify();
            }
        })
        .detach();
        Self {
            origin,
            dark: cx.global::<Features>().dark_preview,
            #[cfg(windows)]
            window: None,
            viewport: Bounds::default(),
            scale: 1.,
            layout: Layout::new(),
            pages: BTreeMap::new(),
            preferred: None,
            sheet: None,
            confirm: None,
            hint: None,
            anchor: None,
            probes: delta::Probes::default(),
            revision: u64::from(session.is_none()),
            rendering: None,
            batch: None,
            prefetch: None,
            _socket: task,
            idle_page,
            clicked: None,
            click_context: None,
            reading_page,
            cell_request: None,
            marker: Default::default(),
            sender,
            saved_source: None,
            output: None,
            session,
            source,
            visible: true,
            ready: Cell::new(ready),
            navigation_id: 0,
            last_cursor: None,
            follow,
            pending: None,
            failure: None,
            issue: None,
            drag: None,
            arrangement: None,
            restore_position: None,
            history: Default::default(),
            last_bar: None,
            reveal_until: None,
            reading: Reading::new(edit, cx),
            pdf: PdfWorker::new(cx.background_executor()),
        }
    }
    pub(super) fn can_reveal(&self) -> bool {
        self.visible && self.session.is_some() && !self.paused()
    }
    pub(super) fn visible(&self) -> bool {
        self.visible
    }
    pub(super) fn hide(&mut self) {
        self.arrangement = None;
        self.pdf.invalidate();
        self.batch = None;
        self.prefetch = None;
        self.set_idle_page(None);
        self.last_cursor = None;
        self.click_context = None;
        self.clicked = None;
        self.visible = false;
        self.anchor = None;
        self.hint = None;
        self.sheet = None;
        self.confirm = None;
        #[cfg(windows)]
        {
            self.window = None;
        }
        self.pending = None;
        self.marker = Default::default();
        self.drag = None;
    }
    pub(super) fn unanswered_source(&self) -> Option<&PathBuf> {
        let (path, _, rev) = self.last_cursor.as_ref()?;
        (*rev == self.revision && *path != self.source && self.probes.wait(Instant::now()))
            .then_some(path)
    }
    pub(super) fn has_anchor(&self) -> bool {
        self.anchor.is_some()
    }
    pub(super) fn request_cursor(
        &mut self,
        path: &PathBuf,
        pos: lsp::Position,
        hint: Hint,
        local_only: bool,
        sync: CursorSync,
        cx: &mut Context<Self>,
    ) -> bool {
        if !sync.allowed(self.follow, false)
            || self.arrangement.is_some()
            || !self.visible
            || self.paused()
            || self.ready.get_mut().is_some()
        {
            return false;
        }
        self.marker.prepare(sync);
        if sync != CursorSync::Follow {
            self.pending = None;
            self.clicked = None;
            self.click_context = None;
        }
        if matches!(sync, CursorSync::Reveal | CursorSync::DoubleClick) {
            self.last_cursor = None;
            self.reveal_until = Some((Instant::now() + Duration::from_secs(2), sync));
        }
        if self.marker.position.is_some()
            && self
                .last_cursor
                .as_ref()
                .is_some_and(|(p, loc, rev)| p == path && *loc == pos && *rev == self.revision)
        {
            return false;
        }
        let same_line = self.last_cursor.as_ref().is_some_and(|(p, old, rev)| {
            p == path && old.line == pos.line && *rev == self.revision
        });
        let same_file = self
            .last_cursor
            .as_ref()
            .is_some_and(|(p, _, rev)| p == path && *rev == self.revision);
        if same_line
            && let Some(point) = self
                .anchor
                .as_ref()
                .and_then(|a| a.moved(&hint, pos.character))
        {
            self.last_cursor = Some((path.clone(), pos, self.revision));
            self.hint = None;
            self.show_cursor(point, true, sync, cx);
            return false;
        }
        if local_only {
            return true;
        }
        self.last_cursor = Some((path.clone(), pos, self.revision));
        self.cell_request = None;
        if let Some(cell) = hint.cell() {
            let id = Instant::now();
            let page = self.layout.current();
            let other = self.layout.visible().map(|r| r.index).find(|i| *i != page);
            if self
                .sender
                .try_send(Lookup::Cell {
                    id,
                    page,
                    other,
                    explicit: sync != CursorSync::Follow,
                    hint: cell,
                })
                .is_ok()
            {
                self.cell_request = Some(id);
                self.hint = None;
                self.clear_marker(cx);
                return false;
            }
        }
        self.probes.sent(Instant::now(), same_file);
        self.hint = Some(hint);
        self.anchor = None;
        true
    }
    pub(super) fn follow(&mut self, value: bool) {
        self.reveal_until = None;
        self.last_cursor = None;
        self.follow = value;
        self.cell_request = None;
        self.hint = None;
        self.anchor = None;
        self.pending = None;
        self.marker = Default::default();
    }
    pub(super) fn current_click(&self, at: Instant) -> bool {
        self.visible
            && !self.paused()
            && self
                .click_context
                .as_ref()
                .is_some_and(|c| c.at == at && c.revision == self.revision)
    }
    pub(super) fn confirm_click(&mut self, at: Instant, cx: &mut Context<Self>) {
        if self.follow
            && cx.global::<Features>().cursor_ring
            && self.current_click(at)
            && let Some(click) = self.click_context.as_ref()
            && click.hit.get().is_some_and(|hit| !hit.words.is_empty())
        {
            self.marker.prepare(CursorSync::Click);
            self.marker.show(click.position, Instant::now());
            cx.notify();
        }
    }
    pub(super) fn click_context(&self) -> Option<(Instant, delta::Click)> {
        // The editor and the preview subscribe to the same project event.
        // Neither subscriber should depend on which one happens to run first.
        let click = self.click_context.as_ref()?;
        if !self.visible || self.paused() || click.at.elapsed() > Duration::from_secs(2) {
            return None;
        }
        let hit = click.hit.get()?;
        (!click.handled.replace(true)).then(|| (click.at, hit.clone()))
    }
    pub(super) fn take_click(&mut self) -> bool {
        self.visible
            && self
                .clicked
                .take()
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
    }
    pub(super) fn has_issue(&self) -> bool {
        self.issue.is_some()
    }

    fn paused(&self) -> bool {
        self.issue.is_some()
            || (self.session.is_some()
                && (self.failure.is_some() || (self.revision == 0 && !self.pages.is_empty())))
    }

    // A manual refresh (or server restart) can itself encounter the
    // compile error. Keep the current surface until its successor mounts.
    pub(super) fn suspend_for_restart(&mut self, cx: &mut Context<Self>) -> bool {
        if self.session.is_none() || self.pages.is_empty() {
            return false;
        }
        self._socket = None;
        self.rendering = None;
        self.error("Restarting Tinymist…", cx);
        true
    }

    pub(super) fn take_display(&mut self, old: &mut Self) {
        if old.source != self.source || old.session.is_none() {
            return;
        }
        self.layout = std::mem::take(&mut old.layout);
        self.pages = std::mem::take(&mut old.pages);
        // Reuse image handles only. Source maps and revision numbers
        // belong to the previous preview session.
        for page in self.pages.values_mut() {
            page.revision = 0;
            page.scene = None;
            page.paper = None;
            page.provisional = false;
        }
    }

    fn hold_preview(&mut self) {
        self.set_idle_page(None);
        self.prefetch = None;
        self.batch = None;
        self.confirm = None;
        self.pending = None;
        self.click_context = None;
        self.clicked = None;
        self.marker = Default::default();
        self.anchor = None;
        self.last_cursor = None;
        self.reveal_until = None;
        self.layout.clamp_cached(&self.pages);
    }

    pub(super) fn set_issue(&mut self, issue: Option<LiveIssue>, cx: &mut Context<Self>) -> bool {
        if self.issue == issue {
            return false;
        }
        let recovered = issue.is_none();
        self.issue = issue;
        if recovered {
            // Restoring the exact text can produce an unchanged socket
            // frame. Resume even if that frame preceded the diagnostic.
            self.failure = None;
            self.refresh(cx);
        } else {
            self.rendering = None;
            self.hold_preview();
        }
        cx.notify();
        recovered
    }

    pub(super) fn error(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.failure = Some(message.into());
        if self.session.is_some() {
            self.hold_preview();
        }
        cx.notify();
    }
    fn clear_marker(&mut self, cx: &mut Context<Self>) {
        self.pending = None;
        self.anchor = None;
        if self.marker.position.take().is_some() {
            cx.notify();
        }
    }

    fn show_cursor(
        &mut self,
        point: (usize, f32, f32),
        mark: bool,
        sync: CursorSync,
        cx: &mut Context<Self>,
    ) {
        if !mark {
            self.clear_marker(cx);
        }
        self.pending = Some(CursorTarget {
            point,
            mark,
            center: sync.auto_center(cx.global::<Features>().always_follow),
        });
        self.apply_jump(cx);
    }
    fn apply_jump(&mut self, cx: &mut Context<Self>) {
        if let Some(CursorTarget {
            point: (index, x, y),
            mark,
            center,
        }) = self.pending
            && self.layout.width > 0.
            && index < self.layout.total
        {
            let old = (self.layout.x, self.layout.y);
            self.layout.reveal_at(index, x, y, center);
            if self.pages.contains_key(&index) {
                self.pending = None;
                // Start at arrival even if exporting a cold page took >400ms.
                if mark
                    && cx.global::<Features>().cursor_ring
                    && self.marker.show((index, x, y), Instant::now())
                {
                    cx.notify();
                }
            }
            log::debug!("Live jump page {}", index + 1);
            if old != (self.layout.x, self.layout.y) {
                self.batch = None;
                self.refresh(cx);
                cx.notify();
            }
        }
    }
    fn request_paint(&self, cx: &mut Context<Self>) {
        cx.notify();
        #[cfg(windows)]
        if let Some(handle) = self.window {
            // Request a normal paint on the window currently showing this page.
            // Windows can merge this with the editor's pending paint. GPUI still
            // owns the frame rate, layout, focus and presentation.
            let _ = handle.update(cx, |_, window, _| {
                use raw_window_handle::{HasWindowHandle, RawWindowHandle};
                use windows::Win32::{Foundation::HWND, Graphics::Gdi::InvalidateRect};
                if let Ok(handle) = HasWindowHandle::window_handle(window)
                    && let RawWindowHandle::Win32(raw) = handle.as_raw()
                {
                    // SAFETY: Only invalidate our own live HWND on the UI thread.
                    // A normal GPUI frame will still run if the request fails.
                    unsafe {
                        let _ = InvalidateRect(Some(HWND(raw.hwnd.get() as *mut _)), None, false);
                    }
                }
            });
        }
    }
    fn resolution(&self) -> u32 {
        // Quantise by 32 physical pixels to avoid rerasterizing on every
        // single pixel of a split-pane resize.
        ((self.layout.width() * self.scale).ceil() as u32)
            .clamp(32, 3072)
            .next_multiple_of(32)
    }
    // Live and save-only Tinymist sessions rely on full-page ink for
    // inverse search. Standalone and compiled PDFs keep page coordinates
    // for text and links but only rasterize the viewport.
    fn pdf_rows(&self, rect: pages::SlotRect, width: u32) -> Option<std::ops::Range<usize>> {
        let current = self.pages.get(&rect.index).filter(|p| {
            p.resolution == width && p.dark == self.dark && p.revision == self.revision
        });
        let height = current
            .and_then(|p| p.paper.as_ref())
            .map_or(0, |p| p.raster_height);
        let (scale, limit) = if height == 0 {
            (width as f32 / self.layout.width(), 16384)
        } else {
            (height as f32 / rect.height, height)
        };
        let rows = super::pdf_source::view_rows(rect.top, self.layout.height, scale, limit);
        super::pdf_source::missing_rows(
            rows,
            limit,
            current
                .into_iter()
                .flat_map(|p| p.image.iter().map(|strip| strip.rows.clone())),
        )
    }

    fn next(&self, prepare: bool) -> Option<Target> {
        if !self.visible
            || self.paused()
            || self.revision == 0
            || self.layout.width <= 0.
            || self.layout.height <= 0.
        {
            return None;
        }
        let width = self.resolution();
        self.layout
            .visible()
            .filter_map(|p| {
                let old = self.pages.get(&p.index);
                if !prepare
                    && let Some(page) = old
                    && page.resolution == width
                    && page.dark == self.dark
                    && (self.session.is_some() || self.pdf_rows(p, width).is_none())
                    && (!page.provisional || self.confirm.is_some())
                    && (page.revision == self.revision
                        || self
                            .batch
                            .as_ref()
                            .is_some_and(|(b, _)| b.waits(p.index, page.revision)))
                {
                    return None;
                }
                // Keep oldest-first scheduling and the first visible page on ties.
                let age = if prepare && self.batch.is_some() {
                    None
                } else {
                    old.map(|page| page.revision)
                };
                let area = (p.top + p.height).min(self.layout.height) - p.top.max(0.);
                Some((
                    age,
                    self.preferred != Some(p.index),
                    -(area as i32),
                    p.index,
                ))
            })
            .min()
            .map(|(_, _, _, index)| Target {
                dark: self.dark,
                index,
                width,
                revision: self.revision,
            })
    }
    pub(super) fn with_output(mut self, output: Option<Arc<saved_preview::Output>>) -> Self {
        self.output = output;
        self
    }
    pub(super) fn use_saved_source(&mut self, base: Option<(PathBuf, Value)>) {
        self.saved_source = base.map(|(base, options)| SavedSource {
            options,
            base,
            file: Default::default(),
        });
        self.set_idle_page(None);
        self.prefetch = None;
        self.batch = None;
        self.confirm = None;
    }
    fn job(&mut self, prepare: bool) -> Option<RenderJob> {
        if prepare && self.saved_source.is_some() {
            return None;
        }
        let target = self.next(prepare)?;
        let previous = self
            .pages
            .get(&target.index)
            .filter(|p| p.resolution == target.width && p.dark == target.dark)
            .map(|p| (p.hash, p.scene.clone(), p.image.clone()));
        let pdf_rows = if self.session.is_none() {
            let rect = self.layout.visible().find(|r| r.index == target.index)?;
            Some(self.pdf_rows(rect, target.width)?)
        } else {
            None
        };
        Some(RenderJob {
            pdf_rows,
            saved_source: self.saved_source.clone(),
            target,
            server: self.session.as_ref().map(|s| Arc::downgrade(&s.server)),
            path: self.source.clone(),
            sheet: self
                .sheet
                .as_ref()
                .filter(|s| s.index == target.index)
                .cloned(),
            verify: !prepare
                && self.confirm.is_none()
                && self
                    .pages
                    .get(&target.index)
                    .is_some_and(|p| p.provisional && p.revision == target.revision),
            saved_pdf: (self.session.is_none() || self.saved_source.is_some())
                .then(|| self.pdf.clone()),
            previous,
        })
    }

    fn second_visible(&self, first: Target) -> Option<RenderJob> {
        // Only a cold scroll can overlap two exports. Keep edits, verification
        // and re-zoom work serial so the first page remains responsive.
        if self.batch.is_some() || self.confirm.is_some() || self.pages.contains_key(&first.index) {
            return None;
        }
        if self.saved_source.is_some() {
            return None;
        }
        let server = Arc::downgrade(&self.session.as_ref()?.server);
        let index = self.layout.visible_pair(
            first.index,
            first.width,
            self.pages.values().map(Page::bytes).sum(),
        )?;
        if self.pages.contains_key(&index) {
            return None;
        }
        Some(RenderJob {
            pdf_rows: None,
            saved_source: None,
            target: Target { index, ..first },
            server: Some(server),
            path: self.source.clone(),
            previous: None,
            sheet: self.sheet.as_ref().filter(|s| s.index == index).cloned(),
            saved_pdf: None,
            verify: false,
        })
    }

    fn set_idle_page(&self, job: Option<RenderJob>) {
        if let Ok(mut page) = self.idle_page.lock() {
            *page = job;
        }
    }

    fn prepare_edit(&mut self) {
        if self.session.is_some() && !self.paused() && !self.pages.is_empty() {
            // Only share the most visible page's existing Arc handles. No
            // image copies, new processes or background polling while idle.
            let job = self.job(true);
            self.set_idle_page(job);
        }
    }

    fn batch_neighbors(&mut self, primary: Option<usize>, cx: &mut Context<Self>) {
        let previous = self.batch.take().map(|(b, _)| b);
        let Some(index) = primary.filter(|_| self.visible && self.failure.is_none()) else {
            return;
        };
        let Some((first, end)) = self.layout.visible_span() else {
            return;
        };
        if first.index == end || !(first.index..=end).contains(&index) {
            return;
        }
        let now = Instant::now();
        let batch = pages::PageBatch::start(previous, index, self.revision, now);
        let delay = batch.delay(now);
        if delay.is_zero()
            || !(first.index..=end).any(|i| {
                self.pages
                    .get(&i)
                    .is_some_and(|old| batch.waits(i, old.revision))
            })
        {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |v, cx| {
                v.batch = None;
                v.refresh(cx);
            })
            .ok();
        });
        self.batch = Some((batch, task));
    }

    // The final export also covers changes that are absent from the
    // vector stream. Coalesce checks while typing, but cap their delay.
    fn confirm_patch(&mut self, index: usize, cx: &mut Context<Self>) {
        let now = Instant::now();
        let batch = pages::PageBatch::start(
            self.confirm.take().map(|(b, _)| b),
            index,
            self.revision,
            now,
        );
        let delay = batch.delay(now);
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |v, cx| {
                v.confirm = None;
                v.refresh(cx);
            })
            .ok();
        });
        self.confirm = Some((batch, task));
    }
    fn receive(&mut self, update: Update, cx: &mut Context<Self>) {
        let pending = match update {
            Update::Cell(id, found) => {
                if self.cell_request != Some(id)
                    || !self.visible
                    || self.paused()
                    || self
                        .last_cursor
                        .as_ref()
                        .is_none_or(|(_, _, rev)| *rev != self.revision)
                {
                    return;
                }
                let reveal = self
                    .reveal_until
                    .take()
                    .and_then(|(end, sync)| (Instant::now() < end).then_some(sync));
                if self.follow || reveal.is_some() {
                    let Some(pos) = found else {
                        return self.clear_marker(cx);
                    };
                    if reveal.is_some() {
                        self.history.record(self.layout.bookmark());
                    }
                    self.show_cursor(pos, true, reveal.unwrap_or(CursorSync::Follow), cx);
                }
                return;
            }
            Update::Jump(pos, sheet) => {
                let (None, Some((_, cursor, _)), Some(hint)) =
                    (&self.cell_request, &self.last_cursor, &self.hint)
                else {
                    return;
                };
                self.probes.reply();
                if self.paused() {
                    return;
                }
                let reveal = self
                    .reveal_until
                    .take()
                    .and_then(|(end, sync)| (Instant::now() < end).then_some(sync));
                if (self.follow || reveal.is_some())
                    && self.visible
                    && self
                        .clicked
                        .is_none_or(|t| t.elapsed() > Duration::from_millis(200))
                {
                    let Some(pos) = pos else {
                        return self.clear_marker(cx);
                    };
                    let located = match sheet {
                        Some(sheet) => match sheet.resolve(pos, hint, cursor.character) {
                            Ok(hit) => hit,
                            Err(()) => return self.clear_marker(cx),
                        },
                        None => None,
                    };
                    let mark = located.is_some();
                    let point = if let Some((point, anchor)) = located {
                        self.anchor = Some(anchor);
                        point
                    } else {
                        self.anchor = None;
                        pos
                    };
                    if reveal.is_some() {
                        self.history.record(self.layout.bookmark());
                    }
                    // A compiler position is a scroll hint. Only a verified
                    // source-to-glyph mapping is precise enough for a ring.
                    self.show_cursor(point, mark, reveal.unwrap_or(CursorSync::Follow), cx);
                }
                return;
            }
            Update::Unchanged
                if self.failure.is_none()
                    && self.revision != 0
                    && (!self.pages.is_empty() || self.rendering.is_some()) =>
            {
                log::trace!("Live unchanged cursor frame");
                return;
            }
            Update::Unchanged => {
                self.sheet = None;
                self.batch = None;
                None
            }
            Update::Changed(pending, preferred, single, sheet) => {
                self.sheet = sheet;
                self.anchor = None;
                self.batch_neighbors(preferred.filter(|_| single), cx);
                self.preferred = preferred;
                pending
            }
        };
        self.pdf.invalidate();
        self.reading.invalidate();
        self.prefetch = None;
        if self.reading.find.is_some() {
            cx.notify();
        }
        for p in self.pages.values_mut() {
            p.paper = None;
        }
        self.revision += 1;
        if self.failure.take().is_some() {
            cx.notify();
        }
        self.start_render(pending, cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.paused() {
            self.layout.clamp_cached(&self.pages);
            return;
        }
        self.start_render(None, cx);
    }

    fn start_render(&mut self, pending: Option<Pending>, cx: &mut Context<Self>) {
        if self.rendering.is_some() {
            return;
        }
        let Some(target) = self.next(false) else {
            self.prepare_edit();
            return;
        };
        // A scroll, resize or newer update may have overtaken the worker.
        // Fall back to the normal visible-page queue in that case.
        let mut pending = pending.filter(|p| p.target == target);
        self.set_idle_page(None);
        self.rendering = Some(cx.spawn(async move |this, cx| {
            let mut failures = 0;
            let mut skipped = std::collections::BTreeSet::new();
            loop {
                // Layout, scale or revision may have changed while the first
                // response was in flight. Drop obsolete second-page work.
                if let Some(p) = pending.as_ref()
                    && !this
                        .update(cx, |v, _| v.next(false) == Some(p.target))
                        .unwrap_or(false)
                {
                    pending = None;
                }
                let queued = pending.is_some();
                let work = if let Some(work) = pending.take() {
                    work
                } else {
                    let Ok(Some((job, second))) = this.update(cx, |v, _| {
                        let job = v.job(false)?;
                        let second = if failures == 0 {
                            v.second_visible(job.target)
                        } else {
                            None
                        };
                        Some((job, second))
                    }) else {
                        break;
                    };
                    let primary = job.start(cx.background_executor());
                    pending = second.map(|j| j.start(cx.background_executor()));
                    primary
                };
                let Target {
                    index,
                    width,
                    revision,
                    dark,
                } = work.target;
                let start = work.start;
                log::trace!("Live export rev={revision} queued={queued}");
                let (total, hash, image, scene, paper) = match work.task.await {
                    Ok(data) => {
                        failures = 0;
                        data
                    }
                    Err(e) => {
                        if this
                            .update(cx, |v, _| {
                                v.dark != dark
                                    || v.revision != revision
                                    || !v.visible
                                    || v.resolution() != width
                            })
                            .unwrap_or(false)
                        {
                            failures = 0;
                            continue;
                        }
                        failures += 1;
                        log::debug!("Live page export: {e}");
                        if failures >= 3 {
                            this.update(cx, |v, cx| {
                                v.error(
                                    if v.session.is_some() {
                                        "Cannot render this revision."
                                    } else {
                                        "Cannot load this PDF page. Refresh the preview."
                                    },
                                    cx,
                                )
                            })
                            .ok();
                            break;
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(150 * failures))
                            .await;
                        continue;
                    }
                };
                let mut empty = false;
                if this
                    .update(cx, |v, cx| {
                        if !v.visible || width != v.resolution() || dark != v.dark {
                            return;
                        }
                        if delta::skip_result(
                            revision,
                            v.revision,
                            total,
                            v.layout.total,
                            v.pages.contains_key(&index),
                            skipped.contains(&index),
                        ) {
                            skipped.insert(index);
                            log::trace!("Live skipped rev={revision} latest={}", v.revision);
                            return;
                        }
                        skipped.remove(&index);
                        let provisional = scene.as_ref().is_some_and(|s| s.provisional);
                        if provisional {
                            v.confirm_patch(index, cx);
                        }
                        if total == 0 {
                            empty = true;
                            v.error("The document has no pages.", cx);
                            return;
                        }
                        let count_changed = v.layout.total != total;
                        v.layout.set_count(total);
                        if v.failure.take().is_some() {
                            cx.notify();
                        }
                        if let Some((size, mut image)) = image {
                            if let Some(sheet) = paper.as_ref()
                                && sheet.raster_height > 0
                                && let Some(old) = v.pages.get(&index)
                                && old.revision == revision
                                && old.resolution == width
                                && old.dark == dark
                                && old.paper.as_ref().is_some_and(|p| {
                                    p.raster_height == sheet.raster_height
                                        && sheet.file_stamp.is_some()
                                        && p.file_stamp == sheet.file_stamp
                                })
                            {
                                let first = image.first().unwrap().rows.start;
                                let end = image.last().unwrap().rows.end;
                                image.extend(
                                    old.image
                                        .iter()
                                        .filter(|s| s.rows.end <= first || s.rows.start >= end)
                                        .cloned(),
                                );
                                image.sort_unstable_by_key(|s| s.rows.start);
                            }
                            // While reading independently of the editor, keep a
                            // surviving line at its screen height across reflow.
                            if !v.follow
                                && v.pending.is_none()
                                && v.restore_position.is_none()
                                && v.layout.current() == index
                                && let Some(old) = v
                                    .pages
                                    .get(&index)
                                    .and_then(|p| p.scene.as_ref()?.sheet.as_ref())
                                && let Some(new) = scene.as_ref().and_then(|s| s.sheet.as_ref())
                                && !Arc::ptr_eq(old, new)
                            {
                                let scale = v.layout.width() / v.layout.size(index).w;
                                let center = (v.layout.y + v.layout.height * 0.5
                                    - v.layout.top(index))
                                    / scale;
                                if let Some(dy) =
                                    new.reading_shift(old, center, v.layout.height * 0.5 / scale)
                                {
                                    v.layout.y += dy * scale;
                                }
                            }
                            v.layout.update_size(index, size);
                            if let Some(old) = v.pages.insert(
                                index,
                                Page {
                                    revision,
                                    dark,
                                    resolution: width,
                                    hash,
                                    scene,
                                    image,
                                    painted: Cell::new(false),
                                    provisional,
                                    paper,
                                },
                            ) {
                                old.release(v.pages.get(&index), cx);
                            }
                            log::trace!(
                                "Live rendered page {}/{} width={} rev={} in {:.1}ms",
                                index + 1,
                                total,
                                width,
                                revision,
                                start.elapsed().as_secs_f64() * 1000.
                            );
                            v.request_paint(cx);
                        } else if let Some(page) = v.pages.get_mut(&index) {
                            page.revision = revision;
                            page.hash = hash;
                            page.scene = scene;
                            page.provisional = provisional;
                        }
                        if count_changed {
                            v.batch = None;
                            cx.notify();
                        }
                        if let Some(pos) = v.restore_position.take() {
                            v.layout.restore(pos);
                        }
                        v.layout.clamp();
                        v.evict(cx);
                        v.apply_jump(cx);
                    })
                    .is_err()
                {
                    return;
                }
                if empty {
                    break;
                }
            }
            this.update(cx, |v, _| {
                v.rendering = None;
                v.prepare_edit();
            })
            .ok();
        }));
    }
    fn evict(&mut self, cx: &mut Context<Self>) {
        let (first, end) = self.layout.cache_span(&self.pages);
        let mut retained = 0;
        if self.session.is_none() {
            for rect in self.layout.visible() {
                let Some(page) = self.pages.get_mut(&rect.index) else {
                    continue;
                };
                let Some(height) = page
                    .paper
                    .as_ref()
                    .map(|p| p.raster_height)
                    .filter(|h| *h > 0)
                else {
                    continue;
                };
                let view = super::pdf_source::view_rows(
                    rect.top,
                    self.layout.height,
                    height as f32 / rect.height,
                    height,
                );
                // Keep a strip behind the viewport for short reverse scrolls.
                page.image.retain(|s| {
                    let keep = s.rows.end + 256 > view.start && s.rows.start < view.end + 256;
                    if !keep {
                        cx.drop_image(s.image.clone(), None);
                    }
                    keep
                });
            }
        }
        self.pages.retain(|&index, p| {
            let keep =
                index < self.layout.total && index >= first.saturating_sub(1) && index <= end + 1;
            if keep {
                // Keep parsed data for at most two visible pages. Adjacent
                // pages retain only their display bitmap.
                if index < first || index > end.min(first + 1) {
                    p.scene = None;
                }
                retained += p.bytes();
            } else {
                p.release(None, cx);
            }
            keep
        });
        let budget = if self.session.is_none() {
            12 * 1024 * 1024
        } else {
            MAX_CACHE
        };
        if retained > budget {
            self.pages.retain(|&index, p| {
                if index < first || index > end {
                    p.release(None, cx);
                    false
                } else {
                    true
                }
            });
        }
    }

    pub(super) fn single_page(&self) -> u32 {
        self.layout.single_page()
    }
    pub(super) fn compact(&self) -> bool {
        self.layout.width < 600.
    }
    pub(super) fn bar(&self) -> (usize, usize, u32, bool, bool) {
        let index = self.layout.current();
        let (back, forward) = self.history.available();
        let percent = (75. * self.layout.width() / self.layout.size(index).w).round() as u32;
        (index + 1, self.layout.total, percent, back, forward)
    }
    pub(super) fn fit(&mut self, kind: &str, cx: &mut Context<Self>) {
        let i = self.layout.current();
        let zoom = match kind {
            "in" => self.layout.zoom * 1.2,
            "out" => self.layout.zoom / 1.2,
            "page" => self.layout.fit_zoom(i),
            "actual" => self.layout.size(i).w * 4. / 3. * self.layout.zoom / self.layout.width(),
            _ => 1.,
        };
        self.zoom(zoom / self.layout.zoom, None, cx);
        if kind == "page" {
            self.layout.y = self.layout.top(i);
            self.scrolled(cx);
        }
    }
    pub(super) fn travel(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(pos) = self.history.step(forward, self.layout.bookmark()) {
            let l = &mut self.layout;
            l.resize(l.width, l.height, pos.zoom, (0., 0.));
            l.restore(pos);
            self.navigated(cx);
        }
    }
    pub(super) fn zoom(&mut self, factor: f32, anchor: Option<(f32, f32)>, cx: &mut Context<Self>) {
        self.prefetch = None;
        let l = &mut self.layout;
        l.resize(
            l.width,
            l.height,
            l.zoom * factor,
            anchor.unwrap_or((l.width * 0.5, l.height * 0.5)),
        );
        self.pending = None;
        self.refresh(cx);
        cx.notify();
    }
    fn pos(&self, p: Point<Pixels>) -> (f32, f32) {
        (
            (p.x - self.viewport.origin.x).into(),
            (p.y - self.viewport.origin.y).into(),
        )
    }
    fn wheel(&mut self, e: &gpui::ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = e.delta.pixel_delta(px(38.));
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        if e.modifiers.control {
            self.zoom((dy / 400.).exp(), Some(self.pos(e.position)), cx);
        } else {
            let previous = (self.layout.x, self.layout.y);
            if e.modifiers.shift && dx == 0. {
                self.layout.x -= dy;
            } else {
                self.layout.x -= dx;
                self.layout.y -= dy;
            }
            self.manual_scroll(previous, cx);
            if self.session.is_some() && self.layout.y != previous.1 && self.layout.total > 2 {
                self.prefetch_neighbor(self.layout.y > previous.1, cx);
            }
        }
        cx.stop_propagation();
    }
    // A settled scroll may warm one following page. Never run an idle loop
    // or hold an extra parsed SVG. Visible pages and new edits take priority.
    fn prefetch_neighbor(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.saved_source.is_some() {
            return;
        }
        self.prefetch = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(95))
                .await;
            let Ok(Some(job)) = this.update(cx, |v, _| {
                if !v.visible || v.rendering.is_some() || v.paused() {
                    return None;
                }
                let width = v.resolution();
                let retained = v.pages.values().map(Page::bytes).sum();
                let index = v.layout.neighbor(forward, width, retained)?;
                if v.pages.get(&index).is_some_and(|p| {
                    p.revision == v.revision && p.resolution == width && p.dark == v.dark
                }) {
                    return None;
                }
                Some(RenderJob {
                    pdf_rows: None,
                    saved_source: None,
                    target: Target {
                        dark: v.dark,
                        index,
                        width,
                        revision: v.revision,
                    },
                    path: v.source.clone(),
                    sheet: None,
                    verify: false,
                    saved_pdf: None,
                    server: Some(Arc::downgrade(&v.session.as_ref()?.server)),
                    previous: None,
                })
            }) else {
                return;
            };
            let Target {
                index,
                width,
                revision,
                dark,
            } = job.target;
            let Ok((count, hash, Some((size, image)), _, _)) =
                job.start(cx.background_executor()).task.await
            else {
                return;
            };
            this.update(cx, |v, cx| {
                if !v.visible
                    || v.revision != revision
                    || v.resolution() != width
                    || v.layout.total != count
                    || v.dark != dark
                    || v.rendering.is_some()
                    || v.layout.neighbor(forward, width, 0) != Some(index)
                {
                    return;
                }
                let page = Page {
                    dark,
                    revision,
                    resolution: width,
                    hash,
                    scene: None,
                    image,
                    painted: Cell::new(false),
                    provisional: false,
                    paper: None,
                };
                let retained: usize = v.pages.values().map(Page::bytes).sum();
                let bytes = page.bytes();
                if bytes > 8 * 1024 * 1024 || retained + bytes > MAX_CACHE {
                    return;
                }
                let Some((first, end)) = v.layout.visible_span() else {
                    return;
                };
                // Reuse the off-screen cache slot behind the reader, instead
                // of retaining an extra full bitmap in both directions.
                v.pages.retain(|&i, old| {
                    let keep = i >= first.index && i <= end;
                    if !keep {
                        old.release(None, cx);
                    }
                    keep
                });
                v.layout.update_size(index, size);
                if let Some(old) = v.pages.insert(index, page) {
                    old.release(None, cx);
                }
                log::trace!("Live prefetched page={} rev={revision}", index + 1);
            })
            .ok();
        }));
    }
    fn manual_scroll(&mut self, previous: (f32, f32), cx: &mut Context<Self>) {
        self.layout.clamp();
        if previous != (self.layout.x, self.layout.y) {
            self.navigated(cx);
        }
    }

    // Called only for user navigation, never for zoom, reflow or a
    // source-to-preview jump. Stop accepting late replies immediately.
    fn navigated(&mut self, cx: &mut Context<Self>) {
        // A pending keystroke can still be waiting for its debounce timer.
        // Even with continuous following, a later manual scroll wins.
        self.navigation_id = self.navigation_id.wrapping_add(1);
        if self.session.is_some()
            && cx.global::<Features>().pause_on_scroll
            && !cx.global::<Features>().always_follow
            && (self.follow || self.reveal_until.is_some() || self.pending.is_some())
            && let Some((owner, _)) = self.origin.clone()
        {
            self.follow(false);
            let id = cx.entity_id();
            cx.defer(move |cx| {
                owner
                    .update(cx, |p, cx| {
                        if !p.live.as_ref().is_some_and(|live| live.entity_id() == id) {
                            return;
                        }
                        p.sync_task = None;
                        if p.follow {
                            p.follow = false;
                            cx.emit(());
                            cx.notify();
                        }
                    })
                    .ok();
            });
        }
        self.scrolled(cx);
    }

    fn scrolled(&mut self, cx: &mut Context<Self>) {
        self.reveal_until = None;
        self.last_cursor = None;
        self.batch = None;
        self.prefetch = None;
        self.pending = None;
        self.layout.clamp();
        if !self.paused() {
            self.evict(cx);
        }
        self.refresh(cx);
        cx.notify();
    }
    fn press(&mut self, e: &gpui::MouseDownEvent, win: &mut Window, cx: &mut Context<Self>) {
        self.drag = None;
        self.reading.anchor = None;
        self.reading.target = None;
        self.reading.dragged = false;
        self.reading.link_press = e.modifiers.control;
        self.click_context = None;
        self.clicked = None;
        let (x, y) = self.pos(e.position);
        if x >= self.layout.width - 10. && self.layout.max_y() > 0. {
            let (top, len) = self.layout.thumb();
            if (top..=top + len).contains(&y) {
                self.drag = Some(y - top);
            } else {
                let previous = (self.layout.x, self.layout.y);
                self.layout.scroll_to_pointer(y, None);
                self.manual_scroll(previous, cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.arrangement.is_some() {
            self.grab_figure(e, win, cx);
            return;
        }
        if self.reading.pending.is_none()
            && !self.paused()
            && let Some((index, x, y)) = self.layout.hit(x, y)
            && self
                .pages
                .get(&index)
                .is_some_and(|p| p.revision == self.revision)
        {
            self.reading.anchor = Some((index, x, y));
            self.reading.selection = None;
            self.reading.want_copy = false;
            if self.session.is_none() || e.modifiers.control {
                win.focus(&self.reading.focus, cx);
            }
            cx.stop_propagation();
            cx.notify();
        }
    }
    fn jump_source(&mut self, index: usize, x: f32, y: f32, cx: &mut Context<Self>) {
        {
            // Zed opens window/showDocument in the active pane. Finish the mouse
            // dispatch and restore the source pane before asking for the jump.
            let Some((preview, owner)) = self.origin.clone() else {
                return;
            };
            let view = cx.weak_entity();
            cx.defer(move |cx| {
                owner
                    .update(cx, |_, win, cx| {
                        let Some(preview) = preview.upgrade() else {
                            return;
                        };
                        let p = preview.read(cx);
                        if p.live
                            .as_ref()
                            .is_none_or(|v| v.entity_id() != view.entity_id())
                        {
                            return;
                        }
                        let workspace = p.workspace.upgrade();
                        let editor = p.editor.upgrade().or_else(|| p.root_editor(cx));
                        if let (Some(ws), Some(editor)) = (workspace, editor) {
                            ws.update(cx, |ws, cx| ws.activate_item(&editor, true, true, win, cx));
                        }
                        view.update(cx, |v, cx| {
                            let hit = Arc::new(OnceLock::new());
                            if v.visible
                                && !v.paused()
                                && v.pages
                                    .get(&index)
                                    .is_some_and(|p| p.revision == v.revision)
                                && v.sender
                                    .try_send(Lookup::Click {
                                        index,
                                        x,
                                        y,
                                        hit: hit.clone(),
                                    })
                                    .is_ok()
                            {
                                v.last_cursor = None;
                                v.cell_request = None;
                                v.anchor = None;
                                let at = Instant::now();
                                v.clicked = Some(at);
                                v.click_context = Some(RecentClick {
                                    at,
                                    position: (index, x, y),
                                    revision: v.revision,
                                    hit,
                                    handled: Cell::new(false),
                                });
                                v.clear_marker(cx);
                            }
                        })
                        .ok();
                    })
                    .ok();
            });
        }
    }
    fn measure(&mut self, rect: Bounds<Pixels>, scale: f32, cx: &mut Context<Self>) {
        if self.viewport == rect && self.scale == scale {
            return;
        }
        self.batch = None;
        self.viewport = rect;
        self.scale = scale;
        self.layout
            .resize_viewport(rect.size.width.into(), rect.size.height.into());
        self.apply_jump(cx);
        self.refresh(cx);
        cx.notify();
    }
    fn paint(&self, b: Bounds<Pixels>, win: &mut Window) {
        let l = &self.layout;
        let now = Instant::now();
        let mut animate = false;
        for rect in l.visible() {
            let origin = b.origin + point(px(l.left()), px(rect.top));
            let area = Bounds::new(origin, size(px(l.width()), px(rect.height)));
            if let Some(p) = self.pages.get(&rect.index) {
                let Some(last) = p.image.last() else { continue };
                let total_rows = p
                    .paper
                    .as_ref()
                    .map(|sheet| sheet.raster_height)
                    .filter(|h| *h > 0)
                    .unwrap_or(last.rows.end);
                let to_y =
                    |row: usize| origin.y + px(rect.height * (row as f32 / total_rows as f32));
                let mut ok = true;
                for strip in &p.image {
                    let y = to_y(strip.rows.start);
                    let bounds = Bounds::new(
                        point(origin.x, y),
                        size(area.size.width, to_y(strip.rows.end) - y),
                    );
                    if win
                        .paint_image(b, bounds, Default::default(), strip.image.clone(), 0, false)
                        .log_err()
                        .is_none()
                    {
                        ok = false;
                    }
                }
                self.highlight(win, rect.index, origin, f32::from(area.size.width), p);
                if let Some(a) = &self.arrangement
                    && p.revision == self.revision
                    && !self.paused()
                {
                    a.paint(win, origin, p, &rect, l, total_rows);
                }
                for (pos, radius, color) in self.marker.frames(now, l.width) {
                    let Some((x, y)) = l.cursor_on(rect.index, Some(pos)) else {
                        continue;
                    };
                    let ring = Bounds::new(
                        origin + point(px(x - radius), px(y - radius)),
                        size(px(2. * radius), px(2. * radius)),
                    );
                    win.paint_quad(gpui::quad(
                        ring,
                        px(radius),
                        gpui::rgba(0),
                        px(pages::RING_BORDER),
                        gpui::rgba(color),
                        gpui::BorderStyle::Solid,
                    ));
                    animate = true;
                }
                if ok {
                    if p.revision != 0
                        && let Some(tx) = self.ready.take()
                    {
                        let _ = tx.try_send(());
                    }
                    if !p.painted.replace(true) {
                        log::trace!(
                            "Live paint rev={} page={} x={} y={} width={} h={} scale={} ms={}",
                            p.revision,
                            rect.index + 1,
                            f32::from(origin.x),
                            f32::from(origin.y),
                            l.width(),
                            rect.height,
                            self.scale,
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis()
                        );
                    }
                }
            } else if !self.paused() {
                win.paint_quad(gpui::fill(
                    area,
                    gpui::rgb(if self.dark { 0x111111 } else { 0xffffff }),
                ));
            }
        }
        if animate {
            win.request_animation_frame();
        }
        if l.max_y() > 0. {
            let (top, h) = self.layout.thumb();
            win.paint_quad(gpui::fill(
                Bounds::new(
                    b.origin + point(px(l.width - 8.), px(top)),
                    size(px(6.), px(h)),
                ),
                gpui::rgba(0x888888aa),
            ));
        }
    }
}

impl Render for Live {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (page, total, percent, back, forward) = self.bar();
        let bar = (page, total, percent, back, forward, self.compact());
        if self.last_bar != Some(bar) {
            self.reading_page.store(page - 1, Ordering::Relaxed);
            self.last_bar = Some(bar);
            let owner = self.origin.as_ref().map(|x| x.0.clone());
            let id = cx.entity_id();
            cx.defer(move |cx| {
                let Some(owner) = owner else { return };
                owner
                    .update(cx, |p, cx| {
                        if p.live.as_ref().is_some_and(|v| v.entity_id() == id) {
                            cx.notify();
                            cx.emit(());
                        }
                    })
                    .ok();
            });
        }
        #[cfg(windows)]
        {
            self.window = Some(Window::window_handle(window));
        }
        if !self.visible {
            self.visible = true;
            self.refresh(cx);
            if self.follow && self.ready.get_mut().is_none() {
                let owner = self.origin.as_ref().map(|x| x.0.clone());
                cx.defer(move |cx| {
                    if let Some(owner) = owner {
                        owner.update(cx, |p, cx| p.schedule_sync(cx)).ok();
                    }
                });
            }
        }
        let weak = cx.weak_entity();
        let container = div()
            .relative()
            .when(self.dark, |d| d.bg(gpui::rgb(0x212121)))
            .flex_1()
            .w_full()
            .min_h_0()
            .overflow_hidden()
            .track_focus(&self.reading.focus)
            .on_key_down(cx.listener(Self::key))
            .on_scroll(cx.listener(Self::wheel))
            .on_pinch(cx.listener(|v, e: &gpui::PinchEvent, _, cx| {
                v.zoom(1. + e.delta, Some(v.pos(e.position)), cx)
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(|v, e: &gpui::MouseMoveEvent, win, cx| {
                if e.pressed_button == Some(MouseButton::Left) && v.arrangement.is_some() {
                    v.move_figure(e.position, e.modifiers.alt, cx);
                }
                if e.pressed_button == Some(MouseButton::Left) && v.reading.anchor.is_some() {
                    v.interact(e.position, false, false, win, cx);
                }
                if let Some(grab) = v.drag {
                    if e.pressed_button != Some(MouseButton::Left) {
                        v.drag = None;
                        return;
                    }
                    let y = v.pos(e.position).1;
                    let previous = (v.layout.x, v.layout.y);
                    v.layout.scroll_to_pointer(y, Some(grab));
                    v.manual_scroll(previous, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, e: &gpui::MouseUpEvent, win, cx| {
                    v.drag = None;
                    if v.arrangement.is_some() {
                        v.release_figure(e, cx);
                    } else {
                        v.interact(e.position, true, e.modifiers.control, win, cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    if let Some(a) = &mut v.arrangement {
                        a.drag = None;
                        cx.notify();
                    }
                    v.drag = None;
                    v.reading.anchor = None;
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, win, cx| {
                        let Some(view) = weak.upgrade() else { return };
                        let v = view.read(cx);
                        let scale = win.scale_factor();
                        if v.viewport != bounds || v.scale != scale {
                            let weak = weak.clone();
                            cx.defer(move |cx| {
                                weak.update(cx, |v, cx| v.measure(bounds, scale, cx)).ok();
                            });
                        }
                        view.read(cx).paint(bounds, win);
                    },
                )
                .size_full(),
            );
        let floating = self.origin.as_ref().filter(|(_, host)| {
            self.session.is_some() && host.window_id() != Window::window_handle(window).window_id()
        });
        if floating.is_none()
            && self.arrangement.is_none()
            && self.issue.is_none()
            && self.failure.is_none()
            && self.revision != 0
        {
            return self.with_controls(container, window, cx).into_any_element();
        }
        let mut body = v_flex().flex_1().min_h_0().w_full();
        if let Some(a) = &self.arrangement {
            let status = if let Some(d) = &a.drag {
                let t = d.target;
                format!(
                    "{}   X {:+.2} mm    Y {:+.2} mm    {:.1}%",
                    if t.overlay { "place" } else { "move" },
                    t.x,
                    t.y,
                    t.percent
                )
            } else {
                a.status.clone()
            };
            body = body.child(
                h_flex()
                    .px_2()
                    .gap_2()
                    .child(
                        Button::new("finish-arrange", layout_text("Done", "完了")).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.arrangement = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(status),
                    ),
            );
        }
        if let Some((owner, _)) = floating {
            body = body.child(h_flex().justify_end().px_2().child(follow_button(
                owner.clone(),
                self.follow,
                cx.global::<Features>().always_follow,
            )));
        }
        if let Some(issue) = self.issue.as_ref() {
            let at = issue.clone();
            let button = Button::new("typst-problem", issue.label.clone())
                .color(Color::Error)
                .tooltip(ui::Tooltip::text(issue.detail.clone()))
                .on_click(cx.listener(move |v, _, _, cx| {
                    let Some((owner, window)) = v.origin.clone() else {
                        return;
                    };
                    let issue = at.clone();
                    cx.defer(move |cx| {
                        window
                            .update(cx, |_, win, cx| {
                                win.activate_window();
                                owner
                                    .update(cx, |p, cx| {
                                        p.go_range(issue.file, issue.range, win, cx)
                                    })
                                    .ok();
                            })
                            .ok();
                    });
                }));
            body = body.child(
                h_flex()
                    .w_full()
                    .px_2()
                    .gap_1()
                    .flex_wrap()
                    .child(button)
                    .when(!self.pages.is_empty(), |row| {
                        row.child(Label::new("Last valid preview").color(Color::Muted))
                    }),
            );
        } else if let Some(message) = &self.failure {
            body = body.child(
                div()
                    .px_2()
                    .text_sm()
                    .child(message.clone())
                    .when(self.paused() && !self.pages.is_empty(), |d| {
                        d.child(" Showing last valid preview.")
                    }),
            );
        } else if self.revision == 0 && !self.pages.is_empty() {
            body = body.child(div().px_2().text_sm().child("Last valid preview"));
        } else if self.pages.is_empty() && self.revision == 0 {
            body = body.child(div().px_2().text_sm().child("Waiting for Tinymist…"));
        }
        body.child(self.with_controls(container, window, cx))
            .into_any_element()
    }
}
