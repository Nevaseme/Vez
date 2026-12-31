// SPDX-License-Identifier: GPL-3.0-or-later
//! One-shot worker operation. Only a new staging file is writable here.
//! The parent publishes it after this process has re-opened and checked it.
use super::{Document, Engine, Handle, Page, Ptr, Rect};
use anyhow::{Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{CStr, c_char, c_ulong},
    fs::File,
    io::{Read, Write},
    path::Path,
};

// Resolve the editing API only for an explicit save. Older reader libraries
// lacking an annotation symbol can still render and search documents.
macro_rules! bindings {
    ($($name:ident ($($arg:ty),*) $(-> $ret:ty)?;)+) => {
        #[allow(non_snake_case)]
        struct Api { $($name: unsafe extern "system" fn($($arg),*) $(-> $ret)?,)+ }
        impl Api {
            fn load(engine: &Engine) -> Result<Self> {
                // SAFETY: these are PDFium's FPDF_CALLCONV declarations.
                // The engine outlives this request and all page handles.
                Ok(unsafe { Self {
                    $($name: *engine._library.get(concat!(stringify!($name), "\0").as_bytes())?,)+
                }})
            }
        }
    }
}
bindings! {
    FPDF_GetSignatureCount(Ptr)->i32;
    FPDF_GetSecurityHandlerRevision(Ptr)->i32;
    FPDF_GetDocPermissions(Ptr)->c_ulong;
    FPDFPage_GetAnnotCount(Ptr)->i32;
    FPDFPage_GetAnnot(Ptr,i32)->Ptr;
    FPDFPage_CreateAnnot(Ptr,i32)->Ptr;
    FPDFPage_RemoveAnnot(Ptr,i32)->i32;
    FPDFPage_CloseAnnot(Ptr);
    FPDFAnnot_SetStringValue(Ptr,*const c_char,*const u16)->i32;
    FPDFAnnot_GetStringValue(Ptr,*const c_char,*mut u16,c_ulong)->c_ulong;
    FPDFAnnot_SetRect(Ptr,*const Rect)->i32;
    FPDFAnnot_SetFlags(Ptr,i32)->i32;
    FPDFAnnot_AppendAttachmentPoints(Ptr,*const [f32;8])->i32;
    FPDFAnnot_SetColor(Ptr,i32,u32,u32,u32,u32)->i32;
    FPDF_SaveAsCopy(Ptr,*mut Writer,c_ulong)->i32;
}

#[repr(C)]
struct Writer {
    version: i32,
    write: unsafe extern "C" fn(*mut Writer, *const u8, c_ulong) -> i32,
    file: File,
    failed: bool,
}

unsafe extern "C" fn block(writer: *mut Writer, data: *const u8, count: c_ulong) -> i32 {
    // SAFETY: synchronous FPDF_SaveAsCopy keeps this Writer live, and supplies
    // a contiguous block valid for the duration of this C callback.
    let writer = unsafe { &mut *writer };
    if count != 0 && !writer.failed {
        writer.failed = data.is_null()
            || count as u64 > isize::MAX as u64
            || writer
                .file
                .write_all(unsafe { std::slice::from_raw_parts(data, count as usize) })
                .is_err();
    }
    i32::from(!writer.failed)
}

#[derive(serde::Deserialize)]
struct Request {
    owner: String,
    previous: Vec<usize>,
    marks: Vec<(usize, usize, usize, String)>,
}

impl Request {
    fn parse(input: impl Read) -> Result<Self> {
        let mut data = Vec::new();
        input.take(8 * 1024 * 1024 + 1).read_to_end(&mut data)?;
        ensure!(data.len() <= 8 * 1024 * 1024, "Annotations too large");
        let req: Self = serde_json::from_slice(&data)?;
        ensure!(
            req.owner.len() == 32
                && req.owner.bytes().all(|b| b.is_ascii_hexdigit())
                && req.marks.len() <= 512
                && req.previous.len() <= 512
                && req.marks.iter().all(|(_, a, b, n)| a < b
                    && *b <= 100_000
                    && !n.contains('\0')
                    && n.encode_utf16().count() <= 2048),
            "Invalid PDF annotations"
        );
        Ok(req)
    }
}

impl Api {
    fn string(&self, a: &Handle, key: &CStr) -> Result<String> {
        // PDFium returns UTF-16LE lengths in bytes, including a trailing NUL.
        unsafe {
            let n = (self.FPDFAnnot_GetStringValue)(a.0, key.as_ptr(), std::ptr::null_mut(), 0);
            if !(2..=16384).contains(&n) || !n.is_multiple_of(2) {
                return Ok(String::new());
            }
            let mut bytes = vec![0u16; n as usize / 2];
            ensure!(
                (self.FPDFAnnot_GetStringValue)(a.0, key.as_ptr(), bytes.as_mut_ptr(), n) == n,
                "Cannot read annotation"
            );
            bytes.pop();
            Ok(String::from_utf16_lossy(&bytes))
        }
    }

    fn add(&self, page: &Page<'_>, glyphs: &[(u32, [f64; 4])], id: &str, note: &str) -> Result<()> {
        let mut boxes: Vec<Rect> = Vec::new();
        for &(ch, [l, b, r, t]) in glyphs {
            if ch < 32 || l >= r || b >= t {
                continue;
            }
            let (l, b, r, t) = (l as f32, b as f32, r as f32, t as f32);
            ensure!(
                [l, b, r, t].into_iter().all(f32::is_finite),
                "Invalid glyph bounds"
            );
            if let Some(prev) = boxes.last_mut()
                && l >= prev.left
                && l <= prev.right + (t - b) * 0.7
                && t.min(prev.top) - b.max(prev.bottom) > (t - b) * 0.45
            {
                prev.top = prev.top.max(t);
                prev.bottom = prev.bottom.min(b);
                prev.right = prev.right.max(r);
            } else {
                ensure!(boxes.len() < 4096, "Highlight too long");
                boxes.push(Rect {
                    left: l,
                    top: t,
                    right: r,
                    bottom: b,
                });
            }
        }
        ensure!(!boxes.is_empty(), "No text in the selected highlight");
        let bounds = Rect {
            left: boxes.iter().map(|r| r.left).reduce(f32::min).unwrap(),
            top: boxes.iter().map(|r| r.top).reduce(f32::max).unwrap(),
            right: boxes.iter().map(|r| r.right).reduce(f32::max).unwrap(),
            bottom: boxes.iter().map(|r| r.bottom).reduce(f32::min).unwrap(),
        };
        // SAFETY: page outlives its annotation; PDFium copies the rectangle,
        // quadrilaterals and NUL-terminated strings during each call.
        unsafe {
            let raw = (self.FPDFPage_CreateAnnot)(page.handle.0, 9); // FPDF_ANNOT_HIGHLIGHT
            ensure!(!raw.is_null(), "Cannot create a highlight");
            let _annotation = Handle(raw, self.FPDFPage_CloseAnnot);
            ensure!(
                (self.FPDFAnnot_SetRect)(raw, &bounds) != 0,
                "Cannot size a highlight"
            );
            for r in boxes {
                let quad = [
                    r.left, r.top, r.right, r.top, r.left, r.bottom, r.right, r.bottom,
                ];
                ensure!(
                    (self.FPDFAnnot_AppendAttachmentPoints)(raw, &quad) != 0,
                    "Cannot place a highlight"
                );
            }
            ensure!(
                (self.FPDFAnnot_SetColor)(raw, 0, 255, 218, 48, 140) != 0
                    && (self.FPDFAnnot_SetFlags)(raw, 4) != 0,
                "Cannot style a highlight"
            );
            for (key, value) in [(c"NM", id), (c"Contents", note)] {
                let data: Vec<_> = value.encode_utf16().chain([0]).collect();
                ensure!(
                    (self.FPDFAnnot_SetStringValue)(raw, key.as_ptr(), data.as_ptr()) != 0,
                    "Cannot write the annotation"
                );
            }
        }
        Ok(())
    }

    fn patch(&self, doc: &Document<'_>, req: &Request, verify: bool) -> Result<()> {
        let prefix = format!("Vez-{}-", req.owner);
        let pages: BTreeSet<_> = req
            .previous
            .iter()
            .copied()
            .chain(req.marks.iter().map(|m| m.0))
            .collect();
        for index in pages {
            let page = doc.page(index)?;
            let raw = page.handle.0;
            let mut found = BTreeMap::new();
            // SAFETY: enumerate valid indices backwards and close every
            // annotation before removing it or closing the page.
            unsafe {
                let count = (self.FPDFPage_GetAnnotCount)(raw);
                ensure!((0..=100_000).contains(&count), "Invalid annotation count");
                for i in (0..count).rev() {
                    let a = (self.FPDFPage_GetAnnot)(raw, i);
                    ensure!(!a.is_null(), "Cannot inspect PDF annotation");
                    let annotation = Handle(a, self.FPDFPage_CloseAnnot);
                    let id = self.string(&annotation, c"NM")?;
                    if !id
                        .strip_prefix(&prefix)
                        .and_then(|n| n.parse::<usize>().ok())
                        .is_some_and(|i| i < 512)
                    {
                        continue;
                    }
                    ensure!(
                        found
                            .insert(id, self.string(&annotation, c"Contents")?)
                            .is_none(),
                        "Duplicate annotation id"
                    );
                    drop(annotation);
                    if !verify {
                        ensure!(
                            (self.FPDFPage_RemoveAnnot)(raw, i) != 0,
                            "Cannot replace annotation"
                        );
                    }
                }
            }
            let mut glyphs = Vec::new();
            for (i, (_, a, b, note)) in req.marks.iter().enumerate().filter(|(_, m)| m.0 == index) {
                let id = format!("{prefix}{i}");
                if verify {
                    ensure!(
                        found.remove(&id).as_ref() == Some(note),
                        "Annotation verification failed"
                    );
                } else {
                    if glyphs.is_empty() {
                        ensure!(
                            page.glyphs(false, |ch, bounds, _| glyphs.push((ch, bounds))),
                            "Cannot load PDF text"
                        );
                    }
                    ensure!(*b <= glyphs.len(), "Selection no longer exists");
                    self.add(&page, &glyphs[*a..*b], &id, note)?;
                }
            }
            ensure!(!verify || found.is_empty(), "Obsolete annotations remain");
        }
        Ok(())
    }
}

pub fn write(engine: &Engine, source: &Path, output: &Path, input: impl Read) -> Result<()> {
    ensure!(
        output.is_absolute()
            && output
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("pdf")),
        "Expected an absolute PDF staging path"
    );
    let req = Request::parse(input)?;
    let api = Api::load(engine)?;
    let file = crate::open(source)?;
    let count = engine.with_file(&file, file.metadata()?.len(), |doc| {
        let raw = doc.handle.0;
        // Reject signed, encrypted and annotation-restricted PDFs.
        ensure!(
            unsafe {
                (api.FPDF_GetSignatureCount)(raw) == 0
                    && (api.FPDF_GetSecurityHandlerRevision)(raw) == -1
                    && ((api.FPDF_GetDocPermissions)(raw) & 32) != 0
            },
            "Cannot modify a signed or protected PDF"
        );
        api.patch(doc, &req, false)?;
        let mut writer = Writer {
            version: 1,
            write: block,
            file: File::create_new(output)?,
            failed: false,
        };
        ensure!(
            unsafe { (api.FPDF_SaveAsCopy)(raw, &mut writer, 2) } != 0 && !writer.failed,
            "Failed to save PDF"
        );
        writer.file.sync_all()?;
        Ok(doc.count)
    })?;
    let saved = crate::open(output)?;
    engine.with_file(&saved, saved.metadata()?.len(), |doc| {
        ensure!(doc.count == count, "Page count changed");
        api.patch(doc, &req, true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_owner_and_ranges_are_rejected() {
        for (owner, marks, valid) in [
            (
                "a".repeat(32),
                serde_json::json!([[0, 0, 5, "日本語🧪"]]),
                true,
            ),
            (
                "a".repeat(32),
                serde_json::json!([[0, 3, 3, "empty"]]),
                false,
            ),
            (
                "a".repeat(32),
                serde_json::json!([[0, 0, 2, "bad\0note"]]),
                false,
            ),
            (
                "a".repeat(32),
                serde_json::json!([[0, 0, 2, "a".repeat(2049)]]),
                false,
            ),
            (String::new(), serde_json::json!([]), false),
        ] {
            let data = serde_json::json!({"owner":owner,"marks":marks,"previous":[]}).to_string();
            assert_eq!(Request::parse(data.as_bytes()).is_ok(), valid);
        }
    }
}
