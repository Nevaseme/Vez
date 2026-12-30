// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

impl RenderJob {
    pub(super) fn start(self, executor: &gpui::BackgroundExecutor) -> Pending {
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
                    let file = saved_preview::pdf(
                        &preview_platform::tinymist()?,
                        &saved.base,
                        &path,
                        &saved.options,
                    )
                    .await?;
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
