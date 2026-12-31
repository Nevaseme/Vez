// SPDX-License-Identifier: GPL-3.0-or-later
//! Inspect image placement and embedded fonts without decoding image bytes.
use super::{Engine, Page, Ptr};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};

type Matrix = [f64; 6];

// PDFium reports matrices relative to the containing form. Image space is
// the unit square. Axis lengths, unlike the bounding box, survive rotation.
fn compose([a, b, c, d, e, f]: Matrix, [x, y, u, v, s, t]: Matrix) -> Matrix {
    [
        a * x + c * y,
        b * x + d * y,
        a * u + c * v,
        b * u + d * v,
        a * s + c * t + e,
        b * s + d * t + f,
    ]
}

fn measure(
    [a, b, c, d, e, f]: Matrix,
    width: u32,
    height: u32,
    page_height: f64,
) -> Option<(f64, [f64; 4])> {
    let (w, h) = (a.hypot(b), c.hypot(d));
    if width == 0 || height == 0 || w < 0.01 || h < 0.01 {
        return None;
    }
    let dpi = (width as f64 * 72. / w).min(height as f64 * 72. / h);
    let bounds = [
        e + a.min(0.) + c.min(0.),
        page_height - (f + b.max(0.) + d.max(0.)),
        e + a.max(0.) + c.max(0.),
        page_height - (f + b.min(0.) + d.min(0.)),
    ];
    (dpi.is_finite() && bounds.iter().all(|v| v.is_finite())).then_some((dpi, bounds))
}

#[derive(Default)]
pub(crate) struct Scan {
    pub fonts: BTreeSet<String>,
    pub images: Vec<Value>,
    objects: usize,
}

struct Sheet<'a> {
    api: &'a Engine,
    number: usize,
    height: f64,
    fonts: HashSet<Ptr>,
    scan: &'a mut Scan,
}

impl Scan {
    pub fn page(&mut self, page: &Page<'_>, number: usize) -> Result<()> {
        let mut sheet = Sheet {
            api: page.doc.api,
            number,
            height: page.height as f64,
            fonts: HashSet::new(),
            scan: self,
        };
        // SAFETY: all handles are borrowed from this page and used before its release.
        unsafe {
            let count = (sheet.api.FPDFPage_CountObjects)(page.handle.0);
            ensure!((0..=50_000).contains(&count), "Invalid page object count");
            for i in 0..count {
                sheet.inspect(
                    (sheet.api.FPDFPage_GetObject)(page.handle.0, i),
                    [1., 0., 0., 1., 0., 0.],
                    0,
                )?;
            }
        }
        Ok(())
    }
}

impl Sheet<'_> {
    fn inspect(&mut self, obj: Ptr, parent: Matrix, depth: usize) -> Result<()> {
        self.scan.objects += 1;
        ensure!(
            !obj.is_null() && self.scan.objects <= 2_000_000 && depth <= 16,
            "Invalid or excessive nested PDF objects"
        );
        let api = self.api;
        // SAFETY: the page is live. Only call type-specific APIs after checking
        // the object type. FS_MATRIX contains six consecutive C floats.
        unsafe {
            let kind = (api.FPDFPageObj_GetType)(obj);
            if kind == 1 {
                let font = (api.FPDFTextObj_GetFont)(obj);
                if !font.is_null() && self.fonts.insert(font) {
                    let mut buf = [0u8; 512];
                    for read in [api.FPDFFont_GetFamilyName, api.FPDFFont_GetBaseFontName] {
                        let n = read(font, buf.as_mut_ptr(), buf.len());
                        if (2..=buf.len()).contains(&n)
                            && buf[n - 1] == 0
                            && let Ok(name) = std::str::from_utf8(&buf[..n - 1])
                        {
                            self.scan.fonts.insert(name.to_owned());
                            ensure!(self.scan.fonts.len() <= 4096, "Too many PDF fonts");
                        }
                    }
                }
                return Ok(());
            }
            if !matches!(kind, 3 | 5) {
                return Ok(());
            }
            let mut local = [0f32; 6];
            ensure!(
                (api.FPDFPageObj_GetMatrix)(obj, &mut local) != 0,
                "Cannot read image transform"
            );
            let matrix = compose(parent, local.map(f64::from));
            ensure!(
                matrix.iter().all(|v| v.is_finite()),
                "Invalid image transform"
            );
            if kind == 5 {
                let count = (api.FPDFFormObj_CountObjects)(obj);
                ensure!((0..=50_000).contains(&count), "Invalid form object count");
                for i in 0..count {
                    self.inspect((api.FPDFFormObj_GetObject)(obj, i as _), matrix, depth + 1)?;
                }
            } else {
                let (mut w, mut h) = (0, 0);
                ensure!(
                    (api.FPDFImageObj_GetImagePixelSize)(obj, &mut w, &mut h) != 0,
                    "Unable to measure PDF image"
                );
                if let Some((dpi, bounds)) = measure(matrix, w, h, self.height) {
                    ensure!(self.scan.images.len() < 32768, "Too many PDF images");
                    self.scan
                        .images
                        .push(json!({"page":self.number,"dpi":dpi,"bounds":bounds}));
                }
            }
        }
        Ok(())
    }
}

#[test]
fn nested_rotated_image_uses_physical_axes_and_top_left_coordinates() {
    let outer = [0., 2., -2., 0., 300., 10.];
    let inner = [72., 0., 0., 36., 5., 10.];
    let (dpi, rect) = measure(compose(outer, inner), 200, 300, 500.).unwrap();
    assert_eq!(dpi, 100.);
    assert_eq!(rect, [208., 336., 280., 480.]);
    assert!(measure([0.; 6], 10, 10, 100.).is_none());
}
