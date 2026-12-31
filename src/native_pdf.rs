// SPDX-License-Identifier: GPL-3.0-or-later
// A page uses PDF points in the same top-left coordinate system as Live.
// The helper returns a length-prefixed text map and, only for saved pages,
// a BGRA bitmap. No DLL is loaded into Zed or the Manager.
use super::super::pdf_source::Glyph;
use super::*;
type Destination = (f32, f32, f32, f32, String);
struct PdfReply {
    metadata: Vec<u8>,
    pixels: Vec<Vec<u8>>,
}

pub(super) struct Paper {
    pub(super) file_stamp: Option<(u64, std::time::SystemTime)>,
    pub(super) raster_height: usize,
    text: Vec<Glyph>,
    links: Vec<Destination>,
}
type Hit = (usize, usize, usize, f32, f32, [f32; 4]);

// Each preview owns one lazily started worker. Take the child out of the
// idle slot before sending anything. Cancelling a partial exchange must
// close its pipes, otherwise the next request could read an old reply.
#[derive(Clone)]
pub(super) struct PdfWorker {
    idle: Arc<smol::lock::Mutex<Option<IdlePdf>>>,
    executor: gpui::BackgroundExecutor,
    // Created only by search/selection. In-flight readers retain the old
    // revision privately if the next socket update arrives during export.
    document: Option<Arc<smol::lock::Mutex<Option<LiveDocument>>>>,
}
struct LiveDocument {
    bytes: Arc<Vec<u8>>,
    since: Instant,
    _expiry: Task<()>,
}

struct IdlePdf {
    child: util::command::Child,
    path: PathBuf,
    since: Instant,
    _expiry: Task<()>,
}

impl PdfWorker {
    pub(super) fn new(executor: &gpui::BackgroundExecutor) -> Self {
        Self {
            idle: Default::default(),
            executor: executor.clone(),
            document: None,
        }
    }

    fn reader(&mut self) -> Self {
        self.document.get_or_insert_with(Default::default);
        self.clone()
    }
    pub(super) fn invalidate(&mut self) {
        self.document = None;
    }

    async fn bytes(&self, server: Arc<LanguageServer>, source: PathBuf) -> Result<Arc<Vec<u8>>> {
        let cache = self.document.as_ref().context("Missing PDF revision")?;
        let mut slot = cache.lock().await;
        let lifetime = Duration::from_secs(6);
        if let Some(doc) = slot.as_ref()
            && doc.since.elapsed() < lifetime
        {
            return Ok(doc.bytes.clone());
        }
        *slot = None;
        let bytes = Arc::new(live_pdf(server, source).await?);
        if bytes.capacity() <= 2 * 1024 * 1024 {
            let weak = Arc::downgrade(cache);
            let since = Instant::now();
            let timer = self.executor.timer(lifetime);
            let expiry = self.executor.spawn(async move {
                timer.await;
                if let Some(cache) = weak.upgrade() {
                    let mut slot = cache.lock().await;
                    if slot.as_ref().is_some_and(|doc| doc.since == since) {
                        *slot = None;
                    }
                }
            });
            *slot = Some(LiveDocument {
                bytes: bytes.clone(),
                since,
                _expiry: expiry,
            });
        }
        Ok(bytes)
    }
    fn start(path: &std::path::Path) -> Result<util::command::Child> {
        use util::command::Stdio;
        let exe = preview_platform::helper("vez-pdf")?;
        Ok(util::command::new_command(&exe)
            .current_dir(exe.parent().context("No app folder")?)
            .arg("pdf-worker")
            .arg(path)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?)
    }

    async fn exchange(
        child: &mut util::command::Child,
        index: usize,
        width: u32,
        input: Option<&[u8]>,
        query: Option<&[u8]>,
        dark: bool,
        rows: Option<std::ops::Range<usize>>,
    ) -> Result<PdfReply> {
        use smol::io::{AsyncReadExt, AsyncWriteExt};
        let writer = child.stdin.as_mut().context("Missing PDF input")?;
        let mut header = [0u8; 17];
        // Empty searches are never sent by Find. An empty payload selects
        // the bounded, one-pass blank-page check instead of a text search.
        header[0] = match query {
            None if rows.is_some() => {
                if dark {
                    5
                } else {
                    4
                }
            }
            None if dark && width > 0 => 3,
            None => 0,
            Some([]) => 2,
            Some(_) => 1,
        };
        header[1..5].copy_from_slice(&u32::try_from(index)?.to_le_bytes());
        header[5..9].copy_from_slice(&width.to_le_bytes());
        let len = if let Some(range) = &rows {
            ensure!(
                query.is_none() && range.start < range.end,
                "Invalid PDF strip"
            );
            header[9..13].copy_from_slice(&u32::try_from(range.start)?.to_le_bytes());
            header[13..].copy_from_slice(&u32::try_from(range.end)?.to_le_bytes());
            17
        } else {
            9
        };
        writer.write_all(&header[..len]).await?;
        for bytes in input.into_iter().chain(query.filter(|q| !q.is_empty())) {
            writer
                .write_all(&u32::try_from(bytes.len())?.to_le_bytes())
                .await?;
            writer.write_all(bytes).await?;
        }
        writer.flush().await?;

        let reader = child.stdout.as_mut().context("Missing PDF output")?;
        let mut size = [0u8; 4];
        reader.read_exact(&mut size).await?;
        let size = u32::from_le_bytes(size) as usize;
        let limit = 4 + 16 * 1024 * 1024 + if width > 0 { 64 * 1024 * 1024 } else { 0 };
        ensure!((1..=limit).contains(&size), "Invalid PDF response size");
        // Search responses are raw JSON. For pages, validate both lengths
        // before reading the image straight into its final allocation.
        let (json_len, image_len) = if query.is_some() {
            (size, 0)
        } else {
            ensure!(size >= 4, "Missing PDF header");
            let mut length = [0; 4];
            reader.read_exact(&mut length).await?;
            let n = u32::from_le_bytes(length) as usize;
            (n, super::super::pdf_source::bitmap_len(size, n, width)?)
        };
        let mut metadata = vec![0; json_len];
        reader.read_exact(&mut metadata).await?;
        // Read directly into each GPUI image. Do not allocate a second page
        // to cut the response into independently disposable strips.
        let mut pixels = Vec::new();
        if image_len > 0 {
            let chunk = if rows.is_some() {
                width as usize * 4 * super::super::pdf_source::STRIP_ROWS
            } else {
                image_len
            };
            for start in (0..image_len).step_by(chunk) {
                let mut part = vec![0; chunk.min(image_len - start)];
                reader.read_exact(&mut part).await?;
                pixels.push(part);
            }
        }
        Ok(PdfReply { metadata, pixels })
    }

    async fn request(
        &self,
        path: &std::path::Path,
        index: usize,
        width: u32,
        input: Option<Arc<Vec<u8>>>,
        query: Option<Vec<u8>>,
        dark: bool,
        rows: Option<std::ops::Range<usize>>,
    ) -> Result<PdfReply> {
        // No file or document is retained by the helper between requests.
        let mut slot = self.idle.lock().await;
        let mut cached = slot
            .take()
            .filter(|idle| idle.path == path)
            .map(|idle| idle.child);
        let (child, bytes) = loop {
            let reused = cached.is_some();
            let mut child = match cached.take() {
                Some(c) => c,
                None => Self::start(path)?,
            };
            match Self::exchange(
                &mut child,
                index,
                width,
                input.as_deref().map(Vec::as_slice),
                query.as_deref(),
                dark,
                rows.clone(),
            )
            .await
            {
                Ok(bytes) => break (child, bytes),
                Err(_) if reused => continue,
                Err(e) => return Err(e.context("PDF helper could not read the document")),
            }
        };
        // Avoid retaining a large process heap between operations.
        if bytes.metadata.len() + bytes.pixels.iter().map(Vec::len).sum::<usize>() + 4
            <= 8 * 1024 * 1024
            && input.as_ref().is_none_or(|b| b.len() <= 8 * 1024 * 1024)
        {
            let since = Instant::now();
            let weak = Arc::downgrade(&self.idle);
            let timer =
                self.executor
                    .timer(Duration::from_secs(if rows.is_some() { 2 } else { 6 }));
            let expiry = self.executor.spawn(async move {
                timer.await;
                if let Some(idle) = weak.upgrade()
                    && let Some(mut slot) = idle.try_lock()
                    && slot.as_ref().is_some_and(|w| w.since == since)
                {
                    *slot = None;
                }
            });
            *slot = Some(IdlePdf {
                child,
                path: path.to_owned(),
                since,
                _expiry: expiry,
            });
        }
        Ok(bytes)
    }
}

fn decode_page(bytes: &[u8]) -> Result<(usize, pages::PageSize, Paper, Vec<[f32; 4]>, usize)> {
    #[derive(serde::Deserialize)]
    struct Metadata(
        usize,
        f32,
        f32,
        Vec<Glyph>,
        Vec<Destination>,
        #[serde(default)] Vec<[f32; 4]>,
        #[serde(default)] usize,
        #[serde(default)] usize,
    );
    let Metadata(count, w, h, text, links, images, raster_height, top) =
        serde_json::from_slice(bytes)?;
    ensure!(
        count > 0 && count <= MAX_PAGES && w > 0. && h > 0. && w.is_finite() && h.is_finite(),
        "Invalid PDF page"
    );
    Ok((
        count,
        pages::PageSize { w, h },
        Paper {
            file_stamp: None,
            text,
            links,
            raster_height,
        },
        images,
        top,
    ))
}

pub(super) async fn saved_page(
    worker: PdfWorker,
    path: PathBuf,
    index: usize,
    width: u32,
    dark: bool,
    rows: Option<std::ops::Range<usize>>,
) -> Result<Rendered> {
    ensure!(width > 0, "Invalid PDF resolution");
    // The helper reopens the path on each request. Never join parts
    // of two exports, including a revision that only changed figures.
    let stamp = || -> Result<_> {
        let meta = std::fs::metadata(&path)?;
        Ok((meta.len(), meta.modified()?))
    };
    let before = rows.as_ref().map(|_| stamp()).transpose()?;
    let reply = worker
        .request(&path, index, width, None, None, dark, rows.clone())
        .await?;
    let (count, size, mut paper, images, mut top) = decode_page(&reply.metadata)?;
    if let Some(before) = before {
        if stamp()? == before {
            paper.file_stamp = Some(before);
        }
    }
    let stride = width as usize * 4;
    let end = top
        .checked_add(reply.pixels.iter().map(Vec::len).sum::<usize>() / stride)
        .context("Invalid PDF offset")?;
    if let Some(rows) = rows {
        let h = paper.raster_height;
        ensure!(
            (1..=16384).contains(&h)
                && top < h
                && top % super::super::pdf_source::STRIP_ROWS == 0
                && end == rows.end.min(h)
                && (top == rows.start || rows.start >= h),
            "Invalid PDF strip"
        );
    } else {
        ensure!(top == 0 && paper.raster_height == 0, "Unexpected PDF strip");
    }
    let mut strips = Vec::with_capacity(reply.pixels.len());
    for mut data in reply.pixels {
        let height = data.len() / stride;
        if dark {
            pages::darken_at(&mut data, width, size, &images, top);
        }
        let pixels =
            image::RgbaImage::from_raw(width, height as u32, data).context("Invalid PDF pixels")?;
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]));
        strips.push(pages::Strip {
            rows: top..top + height,
            image,
        });
        top += height;
    }
    log::debug!("PDF rendered page {}/{} width={width}", index + 1, count);
    Ok((count, 0, Some((size, strips)), None, Some(paper)))
}

pub(in super::super) async fn live_pdf(
    server: Arc<LanguageServer>,
    source: PathBuf,
) -> Result<Vec<u8>> {
    use base64::Engine as _;
    let mut value = command(
        &server,
        "tinymist.exportPdf",
        vec![json!(source), json!({}), json!({"write":false})],
    )
    .await?
    .context("No compiled PDF")?;
    let Value::String(data) = value["data"].take() else {
        anyhow::bail!("No in-memory PDF")
    };
    ensure!(
        data.len() <= 128 * 1024 * 1024,
        "PDF too large for Live. Save the source, then export from PDF mode."
    );
    Ok(base64::engine::general_purpose::STANDARD.decode(&data)?)
}

async fn live_text(
    worker: PdfWorker,
    server: Arc<LanguageServer>,
    source: PathBuf,
    index: usize,
) -> Result<Paper> {
    let bytes = worker.bytes(server, source).await?;
    let result = worker
        .request(
            std::path::Path::new("-"),
            index,
            0,
            Some(bytes),
            None,
            false,
            None,
        )
        .await?;
    Ok(decode_page(&result.metadata)?.2)
}

impl Live {
    pub(in super::super) fn check_pages(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<Vec<(usize, String)>>>> {
        let worker = self.pdf.reader();
        let server = self.session.as_ref()?.server.clone();
        let path = self.source.clone();
        Some(cx.background_spawn(async move {
            // A failed compile may leave the last successful frame in the
            // selection cache. Always compile afresh on an explicit check.
            let bytes = Arc::new(live_pdf(server, path).await?);
            let data = worker
                .request(
                    std::path::Path::new("-"),
                    0,
                    0,
                    Some(bytes),
                    Some(Vec::new()),
                    false,
                    None,
                )
                .await?;
            Ok(serde_json::from_slice(&data.metadata)?)
        }))
    }
    pub(in super::super) fn revision(&self) -> u64 {
        self.revision
    }
    pub(in super::super) fn go_to_page(&mut self, page: usize, cx: &mut Context<Self>) {
        if page > 0 && page <= self.layout.total {
            self.history.record(self.layout.bookmark());
            self.layout.jump(page - 1, 0., 0.);
            self.navigated(cx);
        }
    }
}
async fn search_document(
    worker: PdfWorker,
    server: Option<Arc<LanguageServer>>,
    path: PathBuf,
    query: String,
) -> Result<Vec<Hit>> {
    let (path, bytes) = if let Some(server) = server {
        (PathBuf::from("-"), Some(worker.bytes(server, path).await?))
    } else {
        (path, None)
    };
    let data = worker
        .request(&path, 0, 0, bytes, Some(query.into_bytes()), false, None)
        .await?;
    Ok(serde_json::from_slice(&data.metadata)?)
}

impl Paper {
    fn nearest(&self, x: f32, y: f32) -> Option<usize> {
        self.text
            .iter()
            .enumerate()
            .filter(|(_, g)| g.0 > 32)
            .map(|(i, g)| {
                let dx = (g.1 - x).max(x - g.3).max(0.);
                let dy = (g.2 - y).max(y - g.4).max(0.);
                (i, dx * dx + dy * dy * 6.)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|(_, dist)| *dist < 1600.)
            .map(|p| p.0)
    }
    fn string(&self, from: usize, to: usize) -> String {
        let units = self.text[from..to]
            .iter()
            .flat_map(|g| {
                let mut pair = [0u16; 2];
                if g.0 <= 65535 {
                    pair[0] = g.0 as u16;
                } else if let Some(c) = char::from_u32(g.0) {
                    c.encode_utf16(&mut pair);
                }
                pair
            })
            .filter(|v| *v != 0)
            .collect::<Vec<_>>();
        String::from_utf16_lossy(&units)
    }
    fn line(&self, i: usize) -> (usize, usize) {
        let mut l = i;
        let mut r = i + 1;
        let anchor = self.text[i];
        let same = |g: Glyph| {
            g.0 != 10 && (g.0 == 32 || ((anchor.2 + anchor.4) - (g.2 + g.4)).abs() < 16.)
        };
        while l > 0 && same(self.text[l - 1]) {
            l -= 1;
        }
        while r < self.text.len() && same(self.text[r]) {
            r += 1;
        }
        (l, r)
    }
}

pub(super) struct Correction {
    page: usize,
    position: (f32, f32),
    old: String,
    line: Option<String>,
    equation: Option<u32>,
    fallback: Option<String>,
}
#[derive(Default)]
pub(super) struct Find {
    query: String,
    hits: Vec<Hit>,
    index: usize,
    task: Option<Task<()>>,
}
pub(super) struct Reading {
    pub(super) focus: FocusHandle,
    pub(super) anchor: Option<(usize, f32, f32)>,
    pub(super) dragged: bool,
    pub(super) link_press: bool,
    pub(super) selection: Option<(usize, usize, usize)>,
    // A transient evidence focus. It is never serialized with the user's notes.
    pub(super) excerpt: Option<(usize, [f32; 4])>,
    pub(super) reveal_excerpt: bool,
    marks: Vec<(usize, usize, usize, String)>,
    pub(super) target: Option<(usize, f32, f32, f32, f32, bool, bool)>,
    loading: Option<Task<()>>,
    pub(super) want_copy: bool,
    edit: Option<smol::channel::Sender<pdf_source::EditRequest>>,
    pub(super) pending: Option<Correction>,
    serial: u32,
    field: Option<Entity<Editor>>,
    field_events: Option<Subscription>,
    initial: Option<String>,
    message: Option<SharedString>,
    pub(super) find: Option<Find>,
    page_entry: bool,
    fallback: Option<(PathBuf, u32)>,
    saving: bool,
}
impl Reading {
    pub(super) fn new(
        edit: Option<smol::channel::Sender<pdf_source::EditRequest>>,
        cx: &mut Context<Live>,
    ) -> Self {
        Self {
            focus: cx.focus_handle(),
            anchor: None,
            dragged: false,
            link_press: false,
            selection: None,
            excerpt: None,
            reveal_excerpt: false,
            marks: Vec::new(),
            target: None,
            loading: None,
            want_copy: false,
            edit,
            pending: None,
            serial: 0,
            field: None,
            field_events: None,
            initial: None,
            message: None,
            find: None,
            page_entry: false,
            fallback: None,
            saving: false,
        }
    }
    pub(super) fn invalidate(&mut self) {
        if let Some(find) = self.find.as_mut() {
            *find = Find::default();
            self.message = None;
        }
        self.anchor = None;
        self.excerpt = None;
        self.reveal_excerpt = false;
        self.selection = None;
        self.loading = None;
        self.target = None;
        self.want_copy = false;
    }
    fn dismiss(&mut self) {
        self.page_entry = false;
        self.fallback = None;
        self.invalidate();
        self.field_events = None;
        self.field = None;
        self.initial = None;
        self.message = None;
        self.pending = None;
        self.find = None;
        self.serial = self.serial.wrapping_add(1);
    }
}
impl Live {
    pub(in super::super) fn position(&self) -> pages::Bookmark {
        self.restore_position
            .unwrap_or_else(|| self.layout.bookmark())
    }
    pub(in super::super) fn restore(&mut self, pos: pages::Bookmark) {
        self.layout.zoom = pos.zoom;
        self.restore_position = Some(pos);
    }
    pub(in super::super) fn notes(&self) -> &[(usize, usize, usize, String)] {
        &self.reading.marks
    }
    pub(in super::super) fn notes_mut(&mut self) -> &mut Vec<(usize, usize, usize, String)> {
        &mut self.reading.marks
    }
    pub(in super::super) fn selected_span(&self) -> Option<(usize, usize, usize)> {
        self.reading.selection.filter(|&(_, a, b)| b > a)
    }
    pub(in super::super) fn message(&mut self, text: String, cx: &mut Context<Self>) {
        self.reading.message = Some(text.into());
        cx.notify();
    }
    pub(in super::super) fn show_excerpt(
        &mut self,
        page: usize,
        bounds: Option<[f32; 4]>,
        cx: &mut Context<Self>,
    ) {
        self.reading.excerpt = bounds.map(|rect| (page - 1, rect));
        self.reading.reveal_excerpt = bounds.is_some();
        self.reveal_excerpt_if_ready(page - 1);
        self.refresh(cx);
        cx.notify();
    }

    pub(super) fn reveal_excerpt_if_ready(&mut self, page: usize) {
        if self.reading.reveal_excerpt
            && let Some((target, [l, t, r, b])) = self.reading.excerpt
            && page == target
            && target < self.layout.total
            && self.pages.contains_key(&page)
        {
            self.reading.reveal_excerpt = false;
            self.layout.jump(target, (l + r) * 0.5, (t + b) * 0.5);
        }
    }

    pub(super) fn highlight(
        &self,
        win: &mut Window,
        i: usize,
        origin: Point<Pixels>,
        width: f32,
        page: &Page,
    ) {
        if self.reading.marks.is_empty()
            && self.reading.selection.is_none()
            && self.reading.excerpt.is_none()
        {
            return;
        }
        let scale = width / self.layout.size(i).w;
        if let Some((p, [l, t, r, b])) = self.reading.excerpt
            && p == i
            && page.paper.is_some()
            && r <= self.layout.size(i).w + 1.
            && b <= self.layout.size(i).h + 1.
        {
            let frame = Bounds::new(
                origin + point(px(l * scale - 3.), px(t * scale - 3.)),
                size(px((r - l) * scale + 6.), px((b - t) * scale + 6.)),
            );
            win.paint_quad(gpui::quad(
                frame,
                px(3.),
                gpui::rgba(0xffb00026),
                px(2.),
                gpui::rgba(0xe48800ff),
                gpui::BorderStyle::Solid,
            ));
            if !page.painted.get() {
                log::trace!(
                    "PDF excerpt frame page {} at {l:.2},{t:.2},{r:.2},{b:.2}",
                    i + 1
                );
            }
        }
        let paint = |win: &mut Window, a: usize, b: usize, color: u32| {
            let Some(map) = &page.paper else { return };
            for g in map.text.get(a..b).unwrap_or_default() {
                if g.0 < 32 || g.3 <= g.1 || g.4 <= g.2 {
                    continue;
                }
                let bounds = Bounds::new(
                    origin + point(px(g.1 * scale), px(g.2 * scale)),
                    size(px((g.3 - g.1) * scale), px((g.4 - g.2) * scale)),
                );
                win.paint_quad(gpui::fill(bounds, gpui::rgba(color)));
            }
        };
        for &(p, a, b, _) in &self.reading.marks {
            if p == i {
                paint(win, a, b, 0xffbb005a);
            }
        }
        let Some((index, a, b)) = self.reading.selection else {
            return;
        };
        if index != i {
            return;
        }
        if self.session.is_some()
            && let Some(find) = &self.reading.find
            && let Some(&(p, l, r, _, _, [x, y, right, bottom])) = find.hits.get(find.index)
            && (p, l, r) == (index, a, b)
            && right > x
            && bottom > y
        {
            let bounds = Bounds::new(
                origin + point(px(x * scale), px(y * scale)),
                size(px((right - x) * scale), px((bottom - y) * scale)),
            );
            win.paint_quad(gpui::fill(bounds, gpui::rgba(0x1683ed55)));
            return;
        }
        paint(win, a, b, 0x1683ed55);
    }
    pub(super) fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some((i, a, b)) = self.reading.selection
            && let Some(map) = self.pages.get(&i).and_then(|p| p.paper.as_ref())
            && b <= map.text.len()
        {
            let text = map.string(a, b);
            log::debug!("Preview copied {} characters", text.chars().count());
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        } else if self.reading.loading.is_some() {
            self.reading.want_copy = true;
        }
    }
    pub(super) fn interact(
        &mut self,
        pos: Point<Pixels>,
        released: bool,
        ctrl: bool,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((i, x, y)) = self.reading.anchor else {
            return;
        };
        if released {
            self.reading.anchor = None;
        }
        let (sx, sy) = self.pos(pos);
        let Some((j, u, v)) = self.layout.hit(sx, sy) else {
            self.reading.dragged = true;
            return;
        };
        if i != j || self.reading.saving {
            self.reading.dragged = true;
            return;
        }
        let click = pages::is_click(
            &mut self.reading.dragged,
            (x - u, y - v),
            self.layout.width() / self.layout.size(i).w,
        );
        let ctrl = ctrl || self.reading.link_press;
        if click && !released {
            return;
        }
        if click && self.session.is_some() && !ctrl {
            if self.pages.get(&i).is_some_and(|p| {
                p.revision == self.revision
                    && p.scene
                        .as_ref()
                        .and_then(|s| s.sheet.as_ref())
                        .is_none_or(|s| s.text_at(x, y))
                    && pages::ink_at(
                        &p.image,
                        p.resolution as usize,
                        self.layout.size(i),
                        x,
                        y,
                        |image| image.as_bytes(0),
                    )
            }) {
                self.jump_source(i, x, y, cx);
            }
            return;
        }
        win.focus(&self.reading.focus, cx);
        self.reading.target = Some((i, x, y, u, v, click, released));
        if self.pages.get(&i).is_some_and(|p| p.paper.is_some()) {
            self.read_target(cx);
            return;
        }
        let Some(session) = &self.session else { return };
        if self.reading.loading.is_some() {
            return;
        }
        let task = cx.background_spawn(live_text(
            self.pdf.reader(),
            session.server.clone(),
            self.source.clone(),
            i,
        ));
        let revision = self.revision;
        self.reading.loading = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |v, cx| {
                v.reading.loading = None;
                if v.revision != revision {
                    return;
                }
                match result {
                    Ok(map) => {
                        if let Some(page) = v.pages.get_mut(&i) {
                            page.paper = Some(map);
                            v.read_target(cx);
                        }
                    }
                    Err(e) => {
                        v.reading.message = Some(e.to_string().into());
                        cx.notify();
                    }
                }
            })
            .ok();
        }));
    }
    fn read_target(&mut self, cx: &mut Context<Self>) {
        let Some((i, x, y, u, v, click, end)) = self.reading.target else {
            return;
        };
        let Some(map) = self.pages.get(&i).and_then(|p| p.paper.as_ref()) else {
            return;
        };
        if click
            && let Some((_, _, _, _, link)) = map
                .links
                .iter()
                .find(|l| x >= l.0 && x <= l.2 && y >= l.1 && y <= l.3)
        {
            if let Some(p) = link
                .strip_prefix('#')
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|n| *n < self.layout.total)
            {
                self.history.record(self.layout.bookmark());
                self.layout.jump(p, 0., 0.);
                self.navigated(cx);
            } else if let Ok(url) = url::Url::parse(link)
                && matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some()
            {
                cx.open_url(url.as_str());
            }
            return;
        }
        if click && self.session.is_some() {
            return;
        }
        let Some(start) = map.nearest(x, y) else {
            return;
        };
        let Some(last) = map.nearest(u, v) else {
            return;
        };
        let (l, r) = map.line(start);
        let (a, b) = if click {
            (l, r)
        } else {
            (start.min(last), start.max(last) + 1)
        };
        let editing = end && self.reading.edit.is_some() && self.reading.pending.is_none();
        if editing
            && (self.reading.find.is_some()
                || self.reading.page_entry
                || self.reading.fallback.is_some())
        {
            // Search and correction share a field and Enter handler. Cancel
            // the outstanding search before creating a correction.
            self.reading.dismiss();
        }
        self.reading.selection = Some((i, a, b));
        if editing {
            let wrapped = a < l || b > r;
            let equation = click
                .then(|| pdf_source::equation_number(&map.text, start, self.layout.size(i).w))
                .flatten();
            let mut old = map.string(a, b).trim().to_owned();
            // An empty line hint disables the unanchored fallback. Wrapped
            // selections must resolve through a Tinymist source position.
            let line = (!click).then(|| {
                if wrapped {
                    String::new()
                } else {
                    map.string(l, r).trim().to_owned()
                }
            });
            let mut fallback = None;
            if equation.is_some() {
                old.clear();
            } else if click {
                let text = old.trim_end_matches(['。', '.']);
                if text.ends_with([']', ')', '）', '】', '〕'])
                    && let Some(k) = text.rfind(['[', '(', '（', '【', '〔'])
                    && k >= 4
                    && text[k..]
                        .chars()
                        .skip(1)
                        .take_while(|c| c.is_ascii_digit())
                        .count()
                        + 2
                        == text[k..].chars().count()
                    && map.string(l, start).len() < k
                {
                    fallback = Some(text[..k].trim_end().to_owned());
                }
            }
            let mid = if click { start } else { (a + b - 1) / 2 };
            let glyph = map.text[(a..b)
                .filter(|&j| map.text[j].0 > 32)
                .min_by_key(|&j| j.abs_diff(mid))
                .unwrap_or(mid)];
            self.reading.pending = Some(Correction {
                page: i + 1,
                position: ((glyph.1 + glyph.3) / 2., (glyph.2 + glyph.4) / 2.),
                old,
                line,
                equation,
                fallback,
            });
            self.send_edit(None, cx);
        }
        if self.reading.want_copy {
            self.reading.want_copy = false;
            self.copy(cx);
        }
        cx.notify();
    }
    pub(in super::super) fn disable_pdf_edit(&mut self, cx: &mut Context<Self>) {
        let r = &mut self.reading;
        r.edit = None;
        if let Some(pending) = &r.pending {
            // Invalidate late replies, but let the user copy an unfinished correction.
            if r.field
                .as_ref()
                .is_some_and(|f| f.read(cx).text(cx) != pending.old)
            {
                r.serial = r.serial.wrapping_add(1);
                r.message = Some(
                    ui::vez_i18n::label("Edit PDF is off. Copy any changes before closing.").into(),
                );
            } else {
                r.dismiss();
            }
            r.saving = false;
        }
        cx.notify();
    }

    fn send_edit(&mut self, value: Option<String>, cx: &mut Context<Self>) {
        let Some(edit) = &self.reading.edit else {
            return;
        };
        let Some(p) = &self.reading.pending else {
            return;
        };
        self.reading.serial = self.reading.serial.wrapping_add(1);
        let applying = value.is_some();
        let Ok(page) = u32::try_from(p.page) else {
            self.reading.message = Some("Invalid page / ページ番号が無効です".into());
            cx.notify();
            return;
        };
        let request = pdf_source::EditRequest {
            id: self.reading.serial,
            selection: pdf_source::Selection {
                page,
                old: p.old.clone(),
                line: p.line.clone(),
                equation: p.equation,
                position: p.position,
            },
            replacement: value,
        };
        if !request.within_budget() || edit.try_send(request).is_err() {
            self.reading.message = Some(ui::vez_i18n::Message::ShorterRange.text().into());
            self.reading.pending = None;
            self.reading.field = None;
        } else {
            self.reading.saving = applying;
            self.reading.message = Some(
                if applying {
                    ui::vez_i18n::Message::Saving
                } else {
                    ui::vez_i18n::Message::CheckingSource
                }
                .text()
                .into(),
            );
        }
        cx.notify();
    }
    pub(in super::super) fn reply(
        &mut self,
        id: u32,
        ok: bool,
        retry: bool,
        note: String,
        literal: Option<String>,
        fallback: Option<(PathBuf, u32)>,
        cx: &mut Context<Self>,
    ) {
        if self.reading.serial != id {
            return;
        }
        let applying = self.reading.saving;
        self.reading.fallback = fallback.filter(|_| !ok);
        self.reading.saving = false;
        if ok && applying {
            log::debug!("Preview correction saved");
            self.reading.dismiss();
            self.reading.edit = None;
            self.reading.message = Some(ui::vez_i18n::Message::PdfUpdating.text().into());
            cx.notify();
            return;
        }
        if let Some(edit) = self.reading.pending.as_mut() {
            if ok {
                edit.old = literal.unwrap_or_default();
                self.reading.initial = Some(edit.old.clone());
            } else if !applying {
                if retry && let Some(prefix) = edit.fallback.take() {
                    edit.old = prefix;
                    self.send_edit(None, cx);
                    return;
                }
                self.reading.pending = None;
            }
        }
        self.reading.message = Some(note.into());
        log::debug!("Preview correction ready={ok}");
        cx.notify();
    }

    pub(in super::super) fn find(&mut self, cx: &mut Context<Self>) {
        if self.reading.saving || self.reading.pending.is_some() {
            return;
        }
        self.reading.dismiss();
        self.reading.find = Some(Find::default());
        self.reading.initial = Some(String::new());
        cx.notify();
    }
    pub(in super::super) fn enter_page(&mut self, cx: &mut Context<Self>) {
        if self.reading.saving || self.reading.pending.is_some() {
            return;
        }
        self.reading.dismiss();
        self.reading.page_entry = true;
        self.reading.initial = Some(String::new());
        self.reading.message = Some(format!("Page (1–{})", self.layout.total).into());
        cx.notify();
    }
    fn next_hit(&mut self, back: bool, cx: &mut Context<Self>) {
        let Some(find) = &mut self.reading.find else {
            return;
        };
        let count = find.hits.len();
        if count == 0 {
            self.reading.message = Some("No matches".into());
            cx.notify();
            return;
        }
        find.index = if back {
            (find.index + count - 1) % count
        } else {
            (find.index + 1) % count
        };
        let (p, a, b, x, y, _) = find.hits[find.index];
        self.reading.message = Some(format!("{} / {count}", find.index + 1).into());
        self.reading.selection = Some((p, a, b));
        self.history.record(self.layout.bookmark());
        self.layout.jump(p, x, y);
        self.navigated(cx);
    }
    fn submit(&mut self, back: bool, cx: &mut Context<Self>) {
        if self.reading.saving {
            return;
        }
        let Some(field) = &self.reading.field else {
            return;
        };
        let value = field.read(cx).text(cx);
        if self.reading.page_entry {
            let Some(page) = value
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=self.layout.total).contains(n))
            else {
                self.reading.message =
                    Some(format!("Enter a page from 1 to {}", self.layout.total).into());
                cx.notify();
                return;
            };
            self.history.record(self.layout.bookmark());
            self.reading.dismiss();
            self.layout.y = self.layout.top(page - 1);
            self.navigated(cx);
            return;
        }
        if let Some(find) = &mut self.reading.find {
            if value.is_empty() || value.len() > 16384 {
                return;
            }
            if value == find.query {
                if find.task.is_some() {
                    return;
                }
                self.next_hit(back, cx);
                return;
            }
            find.query = value.clone();
            find.hits.clear();
            self.reading.selection = None;
            self.reading.message = Some("Searching…".into());
            let path = self.source.clone();
            let revision = self.revision;
            let server = self.session.as_ref().map(|s| s.server.clone());
            let search = cx.background_spawn(search_document(
                if server.is_some() {
                    self.pdf.reader()
                } else {
                    self.pdf.clone()
                },
                server,
                path,
                value.clone(),
            ));
            find.task = Some(cx.spawn(async move |this, cx| {
                let result = search.await;
                this.update(cx, |v, cx| {
                    let Some(find) = &mut v.reading.find else {
                        return;
                    };
                    if revision != v.revision || find.query != value {
                        return;
                    }
                    find.task = None;
                    match result {
                        Ok(hits) => {
                            log::debug!("PDF search hits={}", hits.len());
                            find.hits = hits;
                            find.index = if back {
                                0
                            } else {
                                find.hits.len().saturating_sub(1)
                            };
                            v.next_hit(back, cx);
                        }
                        Err(err) => {
                            find.query.clear();
                            v.reading.message = Some(err.to_string().into());
                            cx.notify();
                        }
                    }
                })
                .ok();
            }));
            cx.notify();
        } else {
            self.send_edit(Some(value), cx);
        }
    }
    pub(super) fn key(
        &mut self,
        event: &gpui::KeyDownEvent,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        if key.key == "escape" && self.arrangement.take().is_some() {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match key.key.as_str() {
            "c" if key.modifiers.control && self.reading.field.is_none() => self.copy(cx),
            "g" if key.modifiers.control => self.enter_page(cx),
            "left" | "right" if key.modifiers.alt && self.reading.field.is_none() => {
                self.travel(key.key == "right", cx)
            }
            "f" if key.modifiers.control && !key.modifiers.shift && !key.modifiers.alt => {
                self.find(cx)
            }
            "escape" if !self.reading.saving => {
                self.reading.dismiss();
                win.focus(&self.reading.focus, cx);
                cx.notify();
            }
            "enter" if self.reading.field.is_some() => {
                self.submit(key.modifiers.shift, cx);
                if self.reading.field.is_none() {
                    win.focus(&self.reading.focus, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
    pub(super) fn with_controls(
        &mut self,
        body: impl IntoElement,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if let Some(text) = self.reading.initial.take() {
            log::debug!("Preview field opened");
            let field = cx.new(|cx| {
                let mut e = Editor::single_line(win, cx);
                e.set_text(text, win, cx);
                e
            });
            win.focus(&field.focus_handle(cx), cx);
            self.reading.field_events =
                Some(cx.subscribe(&field, |view, _, event: &EditorEvent, cx| {
                    if matches!(event, EditorEvent::Edited { .. }) {
                        if let Some(find) = view.reading.find.as_mut() {
                            *find = Find::default();
                            view.reading.selection = None;
                            view.reading.message = None;
                        }
                        cx.notify();
                    }
                }));
            self.reading.field = Some(field);
        }
        let mut wrap = v_flex().size_full().min_h_0();
        if self.reading.field.is_some() || self.reading.message.is_some() {
            let mut row = h_flex()
                .w_full()
                .px_2()
                .gap_1()
                .capture_key_down(cx.listener(Self::key));
            if let Some(label) = &self.reading.message {
                wrap = wrap.child(div().px_2().text_sm().child(label.clone()));
            }
            use ui::vez_i18n::label as tr;
            if let Some((file, line)) = self.reading.fallback.clone() {
                row = row.child(Button::new("edit-source", tr("Edit in source")).on_click(
                    cx.listener(move |v, _, _, cx| {
                        let Some((owner, window)) = v.origin.clone() else {
                            return;
                        };
                        let file = file.clone();
                        cx.defer(move |cx| {
                            window
                                .update(cx, |_, win, cx| {
                                    owner
                                        .update(cx, |p, cx| p.go_source(file, line, win, cx))
                                        .ok();
                                })
                                .ok();
                        });
                    }),
                ));
            }
            if let Some(field) = &self.reading.field {
                if let Some(edit) = &self.reading.pending {
                    let value = field.read(cx).text(cx);
                    if value != edit.old && !value.trim().is_empty() {
                        let (old, new) = pdf_source::diff_lines(&edit.old, &value);
                        let status = cx.theme().status();
                        let mut diff = v_flex().w_full().px_2().py_1().text_sm();
                        for (sign, text, color, background) in [
                            ("−", old, status.deleted, status.deleted_background),
                            ("+", new, status.created, status.created_background),
                        ] {
                            diff = diff.child(
                                h_flex()
                                    .w_full()
                                    .items_start()
                                    .bg(background)
                                    .pr_1()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .w(rems(1.5))
                                            .text_center()
                                            .text_color(color)
                                            .child(sign),
                                    )
                                    .child(div().flex_1().min_w_0().child(text)),
                            );
                        }
                        wrap = wrap.child(diff);
                    }
                }
                row = row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .border_1()
                        .border_color(cx.theme().colors().border)
                        .p_1()
                        .child(field.clone()),
                );
                if self.reading.find.is_some() {
                    row = row.child(
                        Button::new("prev-match", "‹")
                            .on_click(cx.listener(|v, _, _, cx| v.submit(true, cx))),
                    );
                }
                row = row.child(
                    Button::new(
                        "commit",
                        tr(if self.reading.page_entry {
                            "Go to page"
                        } else if self.reading.find.is_some() {
                            "Find next"
                        } else {
                            "Apply and save"
                        }),
                    )
                    .disabled(
                        self.reading.saving
                            || (self.reading.pending.is_some() && self.reading.edit.is_none()),
                    )
                    .on_click(cx.listener(|v, _, win, cx| {
                        v.submit(false, cx);
                        if v.reading.field.is_none() {
                            win.focus(&v.reading.focus, cx);
                        }
                    })),
                );
            }
            wrap = wrap.child(
                row.child(
                    Button::new("close-field", tr("Close"))
                        .disabled(self.reading.saving)
                        .on_click(cx.listener(|v, _, win, cx| {
                            v.reading.dismiss();
                            win.focus(&v.reading.focus, cx);
                            cx.notify();
                        })),
                ),
            );
        }
        wrap.child(body)
    }
}
