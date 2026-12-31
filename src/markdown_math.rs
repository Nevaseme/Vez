// SPDX-License-Identifier: GPL-3.0-or-later
//! Per-preview math. Only the current document's equations survive a reparse.
#[path = "math_raster.rs"]
mod raster;

use collections::HashMap;
use gpui::{App, Image, ImageFormat, RenderImage, Rgba, StyledImage, SvgRenderer, Window, img};
use std::{ops::Range, sync::Arc};
use ui::prelude::*;

use super::MarkdownElementBuilder;

#[path = "math_cache.rs"]
mod math_cache;
use math_cache::{Cache, MAX_PIXELS, MAX_UNIQUE};
use std::{collections::BTreeMap, sync::Mutex};

type Key = (bool, Arc<str>);

#[derive(Debug)]
pub(super) struct Equation {
    image: Arc<RenderImage>,
    width_em: f32,
    height_em: f32,
    pixels: usize,
    display: bool,
}

impl Equation {
    pub(super) fn push(
        &self,
        builder: &mut MarkdownElementBuilder,
        range: Range<usize>,
        fenced: bool,
        window: &Window,
    ) {
        builder.flush_text();
        let em = builder.text_style().font_size.to_pixels(window.rem_size());
        let anchor = builder.render_source_anchor(range.clone());
        let formula = div()
            .relative()
            .min_w_0()
            .max_w_full()
            .when(self.display, |d| d.w_full().flex().justify_center().py_1())
            .child(anchor)
            .child(
                img(self.image.clone())
                    .id(("markdown-math", range.start))
                    .min_w_0()
                    .max_w_full()
                    .w(em * self.width_em)
                    .h(em * self.height_em)
                    .object_fit(gpui::ObjectFit::Contain),
            );
        if fenced {
            builder.append_child(formula.into_any_element());
        } else {
            builder.push_image_child(formula);
            builder.modify_current_div(|el| el.items_center());
        }
        builder.current_source_index = range.end;
    }
}

#[derive(Debug, Default)]
pub(super) struct Sheet {
    notice_at: Option<usize>,
    by_offset: BTreeMap<usize, usize>,
    ids: HashMap<Key, usize>,
    formulas: Vec<Key>,
    state: Mutex<State>,
    overflow: bool,
    ink: [f32; 3],
}

#[derive(Debug, Default)]
struct State {
    cache: Cache<Arc<Equation>>,
    pending: bool,
}

impl Sheet {
    pub(super) fn get(
        &self,
        offset: usize,
        builder: &mut MarkdownElementBuilder,
    ) -> Option<Arc<Equation>> {
        if self.notice_at == Some(offset) {
            builder.flush_text();
            let note = ui::vez_i18n::Message::MathBudget.text();
            builder.append_child(
                div()
                    .child(ui::Label::new(note).color(ui::Color::Warning))
                    .into_any_element(),
            );
        }
        let id = *self.by_offset.get(&offset)?;
        self.state.lock().unwrap().cache.get(id).cloned()
    }

    fn cached(&self, key: &Key) -> Option<Arc<Equation>> {
        let id = *self.ids.get(key)?;
        self.state.lock().unwrap().cache.get(id).cloned()
    }

    pub(super) fn release_except(&self, next: Option<&Self>, cx: &mut App) {
        let state = self.state.lock().unwrap();
        for (key, id) in &self.ids {
            if let Some(old) = state.cache.get(*id)
                && !next
                    .and_then(|sheet| sheet.cached(key))
                    .is_some_and(|new| Arc::ptr_eq(&new, old))
            {
                cx.drop_image(old.image.clone(), None);
            }
        }
    }

    // Only overflow documents need viewport tracking. Line bounds include
    // the zero-width source anchors used by already rendered equations.
    pub(super) fn visible(
        self: &Arc<Self>,
        text: &super::RenderedText,
        owner: &gpui::Entity<super::Markdown>,
        cx: &mut App,
    ) {
        if !self.overflow {
            return;
        }
        let mut visible = Vec::new();
        for line in text.lines.iter() {
            if !line
                .visible_bounds
                .get()
                .is_some_and(|b| b.size.height > px(0.))
            {
                continue;
            }
            let Some(first) = line.source_mappings.first() else {
                continue;
            };
            if first.source_index > line.source_end {
                continue;
            }
            for (_, &id) in self.by_offset.range(first.source_index..=line.source_end) {
                if !visible.contains(&id) {
                    visible.push(id);
                }
                if visible.len() == MAX_UNIQUE {
                    break;
                }
            }
            if visible.len() == MAX_UNIQUE {
                break;
            }
        }
        let mut state = self.state.lock().unwrap();
        state.cache.show(&visible);
        if state.pending {
            return;
        }
        // At most four 1-Mpixel rasters are in flight. Never render on the UI
        // thread, nor publish a stale batch after scrolling or reparsing.
        let work = visible
            .into_iter()
            .filter(|&id| state.cache.needed(id))
            .take(4)
            .map(|id| (id, self.formulas[id].clone()))
            .collect::<Vec<_>>();
        if work.is_empty() {
            return;
        }
        state.pending = true;
        drop(state);
        let sheet = Arc::downgrade(self);
        let ink = self.ink;
        let renderer = cx.svg_renderer();
        let task = cx.background_executor().spawn(async move {
            work.into_iter()
                .map(|(id, key)| (id, render(&key, ink, &renderer)))
                .collect::<Vec<_>>()
        });
        owner.update(cx, |_, cx| {
            cx.spawn(async move |owner, cx| {
                let ready = task.await;
                let Some(sheet) = sheet.upgrade() else { return };
                owner
                    .update(cx, |markdown, cx| {
                        if !markdown
                            .parsed_markdown
                            .math
                            .as_ref()
                            .is_some_and(|current| Arc::ptr_eq(&sheet, current))
                        {
                            return;
                        }
                        let mut state = sheet.state.lock().unwrap();
                        state.pending = false;
                        for (id, eq) in ready {
                            if !state.cache.is_visible(id) {
                                continue;
                            }
                            if let Some(eq) = eq {
                                let pixels = eq.pixels;
                                state.cache.insert(id, eq, pixels, |old| {
                                    cx.drop_image(old.image.clone(), None)
                                });
                            } else {
                                state.cache.fail(id);
                            }
                        }
                        drop(state);
                        cx.notify();
                    })
                    .ok();
            })
            .detach();
        });
    }
}

fn render(key: &Key, ink: [f32; 3], renderer: &SvgRenderer) -> Option<Arc<Equation>> {
    let (display, tex) = key;
    let raster = raster::render_bounded(tex, *display, ink, MAX_PIXELS, || {})?;
    let image = Image::from_bytes(ImageFormat::Png, raster.png)
        .to_image_data(renderer.clone())
        .ok()?;
    Some(Arc::new(Equation {
        image,
        width_em: raster.width_em,
        height_em: raster.height_em,
        pixels: raster.pixels,
        display: *display,
    }))
}

pub(super) struct Batch {
    next: Sheet,
    previous: Option<Arc<Sheet>>,
    renderer: SvgRenderer,
    rendered: usize,
    bytes: usize,
}

impl Batch {
    pub(super) fn new(previous: Option<Arc<Sheet>>, cx: &App) -> Self {
        let Rgba { r, g, b, .. } = cx.theme().colors().text.into();
        let ink = [r, g, b];
        Self {
            next: Sheet {
                ink,
                ..Default::default()
            },
            previous: previous.filter(|sheet| sheet.ink == ink),
            renderer: cx.svg_renderer(),
            rendered: 0,
            bytes: 0,
        }
    }

    pub(super) fn record(&mut self, offset: usize, tex: &str, display: bool) {
        let tex = tex.trim();
        if tex.is_empty() {
            return;
        }
        if tex.len() > raster::MAX_BYTES || self.next.by_offset.len() >= 65536 {
            self.next.notice_at.get_or_insert(offset);
            return;
        }
        let key = (display, Arc::<str>::from(tex));
        if let Some(&id) = self.next.ids.get(&key) {
            self.next.by_offset.insert(offset, id);
            return;
        }
        if self.bytes + tex.len() > 4 << 20 || self.next.ids.len() >= 16384 {
            self.next.notice_at.get_or_insert(offset);
            return;
        }
        self.bytes += tex.len();
        let id = self.next.formulas.len();
        self.next.by_offset.insert(offset, id);
        self.next.ids.insert(key.clone(), id);
        self.next.formulas.push(key.clone());
        let cache = &mut self.next.state.get_mut().unwrap().cache;
        let cached = self.previous.as_ref().and_then(|s| s.cached(&key));
        if cached.is_none() && (self.rendered >= MAX_UNIQUE || self.next.overflow) {
            self.next.overflow = true;
            return;
        }
        let equation = cached.or_else(|| {
            self.rendered += 1;
            render(&key, self.next.ink, &self.renderer)
        });
        if let Some(eq) = equation {
            let pixels = eq.pixels;
            if cache.fits(pixels) {
                cache.insert(id, eq, pixels, |_| unreachable!());
            } else {
                self.next.overflow = true;
            }
        } else {
            cache.fail(id);
        }
    }

    pub(super) fn finish(mut self) -> Option<Arc<Sheet>> {
        if self.next.ids.is_empty() && self.next.notice_at.is_none() {
            return None;
        }
        log::debug!(
            "Markdown math: {} offsets, {} unique, {} computed, {} pixels",
            self.next.by_offset.len(),
            self.next.ids.len(),
            self.rendered,
            self.next.state.get_mut().unwrap().cache.pixels
        );
        Some(Arc::new(self.next))
    }
}
