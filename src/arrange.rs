// SPDX-License-Identifier: GPL-3.0-or-later
// No per-page allocations outside layout mode.
use super::super::figures::Transform as FigureTransform;
use super::*;

struct FigureFrame {
    range: std::ops::Range<usize>,
    page: usize,
    rect: [f32; 4],
    paper: (f32, f32),
    original: FigureTransform,
}
pub(super) struct FigureDrag {
    index: usize,
    start: (f32, f32),
    scale: f32,
    resize: bool,
    reset: bool,
    show_image: bool,
    pub(super) target: FigureTransform,
    pub(super) warning: Option<&'static str>,
}
pub(super) struct Arrangement {
    editor: WeakEntity<Editor>,
    buffer: Entity<Buffer>,
    options: Value,
    valid: Box<dyn Fn(&App) -> bool>,
    frames: Vec<FigureFrame>,
    pub(super) drag: Option<FigureDrag>,
    pub(super) status: String,
    _watch: Subscription,
    id: Arc<()>,
}

pub(super) use ui::vez_i18n::text as layout_text;

async fn measure_figures(
    options: Value,
    text: String,
    selection: std::ops::Range<usize>,
) -> Result<Vec<FigureFrame>> {
    let token = format!(
        "{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    );
    let (marked, ranges) = figures::instrument(&text, selection, &token);
    ensure!(
        !ranges.is_empty(),
        "{}",
        layout_text(
            "No figures here. Select a full custom call in the source to arrange it.",
            "配置できる図表がありません。独自の関数は呼び出し全体を選択してください。"
        )
    );
    ensure!(ranges.len() <= 4096, "Too many figures");
    let data = saved_preview::figure_frames(
        &preview_platform::tinymist()?,
        &preview_platform::helper("vez-pdf")?,
        &options,
        marked,
        &token,
    )
    .await?;
    let mut frames = Vec::new();
    for [i, page, x, y, r, b, w, h] in data {
        let Some(&[a, end]) = ranges.get(i as usize) else {
            continue;
        };
        if !(w > 0. && h > 0. && r > x && b > y && r > 0. && b > 0. && x < w && y < h) {
            continue;
        }
        let Some((original, _)) = FigureTransform::parse(&text[a..end]) else {
            continue;
        };
        frames.push(FigureFrame {
            range: a..end,
            page: page as usize,
            rect: [x, y, r - x, b - y],
            paper: (w, h),
            original,
        });
    }
    ensure!(
        !frames.is_empty(),
        "{}",
        layout_text(
            "No single-page figures found.",
            "1ページに収まる図表が見つかりません。"
        )
    );
    // Smaller targets win when two figures overlap.
    frames.sort_by(|a, b| (a.rect[2] * a.rect[3]).total_cmp(&(b.rect[2] * b.rect[3])));
    Ok(frames)
}

impl Live {
    pub(in super::super) fn arrange(
        &mut self,
        editor: WeakEntity<Editor>,
        buffer: Entity<Buffer>,
        options: Value,
        selection: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.arrangement.take().is_some() {
            cx.notify();
            return;
        }
        let version = buffer.read(cx).version();
        let path = path_of(&buffer, cx);
        let tracked = buffer.clone();
        let valid =
            move |cx: &App| tracked.read(cx).version() == version && path_of(&tracked, cx) == path;
        let watch = cx.observe(&buffer, |view, _, cx| {
            if view.arrangement.as_ref().is_some_and(|a| !(a.valid)(cx)) {
                view.arrangement = None;
                cx.notify();
            }
        });
        let id = Arc::new(());
        let text = buffer.read(cx).text();
        let measure = cx.background_spawn(measure_figures(options.clone(), text, selection));
        self.reading.selection = None;
        self.reading.anchor = None;
        self.arrangement = Some(Box::new(Arrangement {
            editor,
            buffer,
            options,
            valid: Box::new(valid),
            frames: Vec::new(),
            drag: None,
            status: layout_text("Locating figures…", "図表の位置を確認中…").into(),
            _watch: watch,
            id: id.clone(),
        }));
        cx.notify();
        // Let the short-lived helper finish cleanup even if Esc is pressed.
        cx.spawn(async move |this,cx| {
            let result=measure.await;
            this.update(cx,|v,cx| {
                let Some(a)=v.arrangement.as_mut().filter(|a|Arc::ptr_eq(&id,&a.id)) else{return};
                match result {
                    Ok(frames)=>{
                        a.frames=frames;
                        a.status=layout_text("Drag to move · Corner to resize · Alt toggles overlay · Double-click to reset",
                        "ドラッグで移動・右下で拡縮・Alt で重ね配置を切替・ダブルクリックで元に戻す").into();
                    }
                    Err(e)=>a.status=e.to_string().chars().take(220).collect(),
                }
                cx.notify();
            }).ok();
        }).detach();
    }

    pub(super) fn grab_figure(
        &mut self,
        e: &gpui::MouseDownEvent,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        win.focus(&self.reading.focus, cx);
        if self.paused() {
            return;
        }
        let pos = self.pos(e.position);
        let Some((page, x, y)) = self.layout.hit(pos.0, pos.1) else {
            return;
        };
        let paper = self.layout.size(page);
        let scale = self.layout.width() / paper.w;
        let Some(a) = self.arrangement.as_mut() else {
            return;
        };
        a.drag = None;
        if !(a.valid)(cx)
            || !self
                .pages
                .get(&page)
                .is_some_and(|p| p.revision == self.revision)
        {
            return;
        }
        for (index, f) in a.frames.iter().enumerate() {
            if f.page != page || !f.matches(paper) {
                continue;
            }
            let [l, t, w, h] = f.rect;
            let resize = ((l + w - x) * scale).abs() <= 8. && ((t + h - y) * scale).abs() <= 8.;
            if resize || ((l..=l + w).contains(&x) && (t..=t + h).contains(&y)) {
                a.drag = Some(FigureDrag {
                    index,
                    start: (e.position.x.into(), e.position.y.into()),
                    scale,
                    resize,
                    reset: e.click_count == 2,
                    show_image: ui::vez_i18n::option("drag-contents"),
                    target: f.original,
                    warning: None,
                });
                cx.notify();
                return;
            }
        }
    }

    pub(super) fn move_figure(&mut self, pos: Point<Pixels>, alt: bool, cx: &mut Context<Self>) {
        let (x, y) = (f32::from(pos.x), f32::from(pos.y));
        let Some(a) = self.arrangement.as_mut() else {
            return;
        };
        let Some(d) = &mut a.drag else { return };
        let f = &a.frames[d.index];
        let dx = x - d.start.0;
        let dy = y - d.start.1;
        d.target = if d.reset {
            FigureTransform::default()
        } else if dx.abs() + dy.abs() < 2. {
            f.original
        } else {
            f.original.drag(
                (dx / d.scale, dy / d.scale),
                (f.rect[2], f.rect[3]),
                d.resize,
                alt,
            )
        };
        let target = d.target.project(f.original, f.rect);
        let [x, y, w, h] = target;
        d.warning = if d.reset || d.target == f.original {
            None
        } else if x < 0. || y < 0. || x + w > f.paper.0 || y + h > f.paper.1 {
            Some(ui::vez_i18n::Message::FigureOutside.text())
        } else if a.frames.iter().enumerate().any(|(i, other)| {
            i != d.index && other.page == f.page && figures::overlaps(target, other.rect)
        }) {
            Some(ui::vez_i18n::Message::FigureOverlap.text())
        } else if self
            .pages
            .get(&f.page)
            .filter(|page| page.revision == self.revision)
            .and_then(|page| page.scene.as_ref()?.sheet.as_ref())
            .is_some_and(|sheet| sheet.overlaps_text(f.rect, target))
        {
            Some(ui::vez_i18n::Message::TextOverlap.text())
        } else {
            None
        };
        cx.notify();
    }

    pub(super) fn release_figure(&mut self, e: &gpui::MouseUpEvent, cx: &mut Context<Self>) {
        self.move_figure(e.position, e.modifiers.alt, cx);
        let Some(a) = self.arrangement.as_mut() else {
            return;
        };
        let Some(d) = a.drag.take() else { return };
        let frame = &a.frames[d.index];
        if d.target == frame.original {
            return;
        }
        let range = frame.range.clone();
        let Some(ed) = a.editor.upgrade() else { return };
        let b = a.buffer.read(cx);
        if !(a.valid)(cx)
            || b.has_conflict()
            || b.read_only()
            || ed.read(cx).read_only(cx)
            || source(&ed, cx).as_ref() != Some(&a.buffer)
            || !valid_edit_range(b, range.start, range.end)
        {
            return;
        }
        let text = b.text();
        let Some((original, body)) = FigureTransform::parse(&text[range.clone()]) else {
            return;
        };
        if original != frame.original {
            return;
        }
        let replacement = d.target.wrap(body);
        let Some(a) = self.arrangement.take() else {
            return;
        };
        if self.paused() {
            cx.notify();
            return;
        }
        let next = range.start..range.start + replacement.len();
        a.buffer.update(cx, |b, cx| {
            b.finalize_last_transaction();
            b.edit([(range, replacement)], None, cx);
            b.finalize_last_transaction();
        });
        if self.saved_source.is_some() {
            cx.notify();
        } else {
            self.arrange(a.editor, a.buffer, a.options, next, cx);
        }
    }
}

impl FigureFrame {
    fn matches(&self, paper: pages::PageSize) -> bool {
        (self.paper.0 - paper.w).abs() < 1. && (self.paper.1 - paper.h).abs() < 1.
    }
}

impl Arrangement {
    pub(super) fn paint(
        &self,
        win: &mut Window,
        origin: Point<Pixels>,
        page: &Page,
        slot: &pages::SlotRect,
        layout: &Layout,
        rows: usize,
    ) {
        let paper = layout.size(slot.index);
        let scale = layout.width() / paper.w;
        for (i, f) in self.frames.iter().enumerate().rev() {
            if f.page != slot.index || !f.matches(paper) {
                continue;
            }
            let [x, y, _, _] = f.rect;
            let drag = self.drag.as_ref().filter(|d| d.index == i);
            let t = drag.map_or(f.original, |d| d.target);
            let z = t.percent / f.original.percent;
            let [left, top, width, height] = t.project(f.original, f.rect);
            let at = origin + point(px(left * scale), px(top * scale));
            let bounds = Bounds::new(at, size(px(width * scale), px(height * scale)));
            if drag.is_some_and(|d| d.show_image) && rows > 0 {
                // Clip the existing GPU strips. No new bitmap, file, or compiler request.
                for strip in &page.image {
                    let row = |n: usize| slot.height * n as f32 / rows as f32;
                    let src = Bounds::new(
                        at + point(
                            px(-x * scale * z),
                            px((row(strip.rows.start) - y * scale) * z),
                        ),
                        size(
                            px(layout.width() * z),
                            px((row(strip.rows.end) - row(strip.rows.start)) * z),
                        ),
                    );
                    win.paint_image(
                        bounds,
                        src,
                        Default::default(),
                        strip.image.clone(),
                        0,
                        false,
                    )
                    .log_err();
                }
            }
            let color = gpui::rgba(if drag.is_some_and(|d| d.warning.is_some()) {
                0xd94444ff
            } else if t.overlay {
                0xe38823ff
            } else {
                0x2582e6ff
            });
            win.paint_quad(gpui::quad(
                bounds,
                px(1.),
                gpui::rgba(0x2288ff0d),
                px(if drag.is_some() { 2. } else { 1. }),
                color,
                gpui::BorderStyle::Solid,
            ));
            win.paint_quad(gpui::fill(
                Bounds::new(
                    at + point(bounds.size.width - px(5.), bounds.size.height - px(5.)),
                    size(px(10.), px(10.)),
                ),
                color,
            ));
        }
    }
}
