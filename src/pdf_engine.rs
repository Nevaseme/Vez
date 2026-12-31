// SPDX-License-Identifier: GPL-3.0-or-later
//! Narrow bindings to the PDFium public C headers shipped with the reader.
//! The worker is single threaded. A document borrows its backing store for
//! one request. No PDFium object or untrusted file handle enters the editor.
#[path = "pdf_annotations.rs"]
pub(crate) mod annotations;
#[path = "pdf_quality.rs"]
pub(crate) mod quality;
#[path = "pdf_quotes.rs"]
pub(crate) mod quotes;
#[path = "pdf_report.rs"]
pub(crate) mod report;

use anyhow::{Result, ensure};
use libloading::Library;
use std::{
    ffi::{c_ulong, c_void},
    fs::File,
    io::{Read, Seek, SeekFrom},
    ptr::{null, null_mut},
};

type Ptr = *mut c_void;
#[repr(C)]
#[derive(Default)]
struct Rect {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

#[repr(C)]
struct Access {
    length: c_ulong,
    read: unsafe extern "C" fn(Ptr, c_ulong, *mut u8, c_ulong) -> i32,
    context: Ptr,
}

// FPDF_FILEACCESS uses the C ABI even on Windows. PDFium owns the output
// buffer. Never let errors unwind across the callback boundary.
unsafe extern "C" fn read_block(context: Ptr, offset: c_ulong, dst: *mut u8, len: c_ulong) -> i32 {
    if len == 0 {
        return 1;
    }
    if dst.is_null() || len as u64 > isize::MAX as u64 {
        return 0;
    }
    // SAFETY: with_file keeps the input alive through FPDF_CloseDocument.
    let mut file = unsafe { &*context.cast::<File>() };
    if file.seek(SeekFrom::Start(offset as u64)).is_err() {
        return 0;
    }
    // SAFETY: PDFium provides len writable bytes. Initialize before exposing
    // them as a slice to Read. No intermediate stream or page-sized copy.
    let buffer = unsafe {
        dst.write_bytes(0, len as usize);
        std::slice::from_raw_parts_mut(dst, len as usize)
    };
    i32::from(file.read_exact(buffer).is_ok())
}

macro_rules! api {
    ($($function:ident ($($arg:ty),*) $(-> $ret:ty)?;)+) => {
        #[allow(non_snake_case)]
        pub struct Engine {
            _library: Library,
            $($function: unsafe extern "system" fn($($arg),*) $(-> $ret)?,)+
        }
        impl Engine {
            pub fn load() -> Result<Self> {
                let mut path = std::env::current_exe()?;
                path.set_file_name(format!("{}pdfium{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX));
                // SAFETY: Load only the packaged library next to this executable.
                // Symbols use FPDF_CALLCONV and the platform's C unsigned long.
                unsafe {
                    let library = Library::new(path)?;
                    let engine = Self {
                        $($function: *library.get(concat!(stringify!($function), "\0").as_bytes())?,)+
                        _library: library,
                    };
                    (engine.FPDF_InitLibrary)();
                    Ok(engine)
                }
            }
        }
    }
}
api! {
    FPDF_InitLibrary();
    FPDF_DestroyLibrary();
    FPDF_LoadMemDocument64(*const u8,usize,*const u8)->Ptr;
    FPDF_LoadCustomDocument(*mut Access,*const u8)->Ptr;
    FPDF_CloseDocument(Ptr);
    FPDF_GetPageCount(Ptr)->i32;
    FPDF_LoadPage(Ptr,i32)->Ptr;
    FPDF_ClosePage(Ptr);
    FPDF_GetPageWidthF(Ptr)->f32;
    FPDF_GetPageHeightF(Ptr)->f32;
    FPDFBitmap_CreateEx(i32,i32,i32,Ptr,i32)->Ptr;
    FPDFBitmap_Destroy(Ptr);
    FPDF_RenderPageBitmap(Ptr,Ptr,i32,i32,i32,i32,i32,i32);
    FPDFText_LoadPage(Ptr)->Ptr;
    FPDFText_ClosePage(Ptr);
    FPDFText_CountChars(Ptr)->i32;
    FPDFText_GetUnicode(Ptr,i32)->u32;
    FPDFText_GetCharBox(Ptr,i32,*mut f64,*mut f64,*mut f64,*mut f64)->i32;
    FPDFText_GetFontSize(Ptr,i32)->f64;
    FPDFPage_CountObjects(Ptr)->i32;
    FPDFPage_GetObject(Ptr,i32)->Ptr;
    FPDFPageObj_GetType(Ptr)->i32;
    FPDFPageObj_GetMatrix(Ptr,*mut [f32;6])->i32;
    FPDFImageObj_GetImagePixelSize(Ptr,*mut u32,*mut u32)->i32;
    FPDFFormObj_CountObjects(Ptr)->i32;
    FPDFFormObj_GetObject(Ptr,c_ulong)->Ptr;
    FPDFTextObj_GetFont(Ptr)->Ptr;
    FPDFFont_GetFamilyName(Ptr,*mut u8,usize)->usize;
    FPDFFont_GetBaseFontName(Ptr,*mut u8,usize)->usize;
    FPDFPageObj_GetBounds(Ptr,*mut f32,*mut f32,*mut f32,*mut f32)->i32;
    FPDFLink_Enumerate(Ptr,*mut i32,*mut Ptr)->i32;
    FPDFLink_GetAnnotRect(Ptr,*mut Rect)->i32;
    FPDFLink_GetAction(Ptr)->Ptr;
    FPDFLink_GetDest(Ptr,Ptr)->Ptr;
    FPDFAction_GetDest(Ptr,Ptr)->Ptr;
    FPDFAction_GetType(Ptr)->c_ulong;
    FPDFAction_GetURIPath(Ptr,Ptr,*mut u8,c_ulong)->c_ulong;
    FPDFDest_GetDestPageIndex(Ptr,Ptr)->i32;
    FPDFBookmark_GetFirstChild(Ptr,Ptr)->Ptr;
    FPDFBookmark_GetNextSibling(Ptr,Ptr)->Ptr;
    FPDFBookmark_GetTitle(Ptr,*mut u16,c_ulong)->c_ulong;
    FPDFBookmark_GetDest(Ptr,Ptr)->Ptr;
    FPDFBookmark_GetAction(Ptr)->Ptr;
}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe { (self.FPDF_DestroyLibrary)() }
    }
}
struct Handle(Ptr, unsafe extern "system" fn(Ptr));
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { (self.1)(self.0) }
    }
}

pub struct Document<'a> {
    api: &'a Engine,
    handle: Handle,
    pub count: usize,
}
pub struct Page<'a> {
    doc: &'a Document<'a>,
    handle: Handle,
    pub width: f32,
    pub height: f32,
}
pub type Link = (f32, f32, f32, f32, String);
pub type Bounds = [f64; 4];

impl Engine {
    fn document(&self, raw: Ptr) -> Result<Document<'_>> {
        ensure!(!raw.is_null(), "Could not open PDF");
        let handle = Handle(raw, self.FPDF_CloseDocument);
        let count = unsafe { (self.FPDF_GetPageCount)(raw) };
        ensure!((1..=100_000).contains(&count), "Invalid page count");
        Ok(Document {
            api: self,
            handle,
            count: count as usize,
        })
    }
    pub fn with_file<T>(
        &self,
        file: &File,
        size: u64,
        run: impl FnOnce(&Document<'_>) -> Result<T>,
    ) -> Result<T> {
        ensure!((5..=u32::MAX as u64).contains(&size), "Invalid PDF size");
        let mut access = Access {
            length: size as c_ulong,
            read: read_block,
            context: std::ptr::from_ref(file).cast_mut().cast(),
        };
        // The closure cannot retain the document. Drop it while access is live.
        let doc = self.document(unsafe { (self.FPDF_LoadCustomDocument)(&mut access, null()) })?;
        run(&doc)
    }
    pub fn from_memory<'a>(&'a self, bytes: &'a [u8]) -> Result<Document<'a>> {
        self.document(unsafe { (self.FPDF_LoadMemDocument64)(bytes.as_ptr(), bytes.len(), null()) })
    }
}

impl Document<'_> {
    pub fn page(&self, index: usize) -> Result<Page<'_>> {
        ensure!(index < self.count, "Invalid PDF page");
        let api = self.api;
        // SAFETY: document outlives page, all handles checked before use.
        unsafe {
            let pg = (api.FPDF_LoadPage)(self.handle.0, index as i32);
            ensure!(!pg.is_null(), "Cannot read PDF page");
            let handle = Handle(pg, api.FPDF_ClosePage);
            let width = (api.FPDF_GetPageWidthF)(pg);
            let height = (api.FPDF_GetPageHeightF)(pg);
            ensure!(
                width > 0. && width < 1e6 && height > 0. && height < 1e6,
                "Invalid PDF dimensions"
            );
            Ok(Page {
                doc: self,
                handle,
                width,
                height,
            })
        }
    }
}

impl Page<'_> {
    pub fn render(
        &self,
        width: usize,
        height: usize,
        top: usize,
        end: usize,
        annotations: bool,
    ) -> Result<Vec<u8>> {
        self.render_region(width, height, [0, top, width, end], annotations)
    }

    pub fn render_region(
        &self,
        page_width: usize,
        page_height: usize,
        [left, top, right, bottom]: [usize; 4],
        annotations: bool,
    ) -> Result<Vec<u8>> {
        ensure!(
            left < right
                && right <= page_width
                && page_width <= 3072
                && top < bottom
                && bottom <= page_height
                && page_height <= 16384,
            "Invalid bitmap dimensions"
        );
        let width = right - left;
        let rows = bottom - top;
        ensure!(width * rows <= 16_777_216, "PDF image too large");
        let api = self.doc.api;
        let mut data = vec![255u8; width * rows * 4];
        // SAFETY: format BGRA, bounded dimensions, stride matches allocation.
        // Bitmap is destroyed before the caller receives the pixel buffer.
        unsafe {
            let bmp = (api.FPDFBitmap_CreateEx)(
                width as i32,
                rows as i32,
                4,
                data.as_mut_ptr().cast(),
                (4 * width) as i32,
            );
            ensure!(!bmp.is_null(), "Could not create PDF bitmap");
            let _bmp = Handle(bmp, api.FPDFBitmap_Destroy);
            (api.FPDF_RenderPageBitmap)(
                bmp,
                self.handle.0,
                -(left as i32),
                -(top as i32),
                page_width as i32,
                page_height as i32,
                0,
                i32::from(annotations),
            );
        }
        Ok(data)
    }
    // Bounds are left, bottom, right, top in the PDF coordinate system.
    pub fn glyphs(&self, inspect: bool, visit: impl FnMut(u32, Bounds, f64)) -> bool {
        self.read_glyphs(inspect, None, visit)
    }

    pub fn read_glyphs(
        &self,
        inspect: bool,
        remaining: Option<&mut usize>,
        mut visit: impl FnMut(u32, Bounds, f64),
    ) -> bool {
        let api = self.doc.api;
        unsafe {
            let text = (api.FPDFText_LoadPage)(self.handle.0);
            if text.is_null() {
                return false;
            }
            let _text = Handle(text, api.FPDFText_ClosePage);
            let count = (api.FPDFText_CountChars)(text);
            if let Some(remaining) = remaining {
                let objects = (api.FPDFPage_CountObjects)(self.handle.0);
                if !(0..=60_000).contains(&count)
                    || !(0..=50_000).contains(&objects)
                    || count as usize > *remaining
                {
                    return false;
                }
                *remaining -= count as usize;
            }
            let count = count.min(if inspect { 60_000 } else { 100_000 });
            for i in 0..count {
                let ch = (api.FPDFText_GetUnicode)(text, i);
                if matches!(ch, 0 | 13) {
                    continue;
                }
                let (mut l, mut b, mut r, mut t) = (0., 0., 0., 0.);
                if (api.FPDFText_GetCharBox)(text, i, &mut l, &mut r, &mut b, &mut t) == 0 {
                    continue;
                }
                let bounds = [l, b, r, t];
                if !bounds.into_iter().all(f64::is_finite) {
                    continue;
                }
                let size =
                    if inspect && t < self.height as f64 * 0.18 && t > self.height as f64 * 0.07 {
                        (api.FPDFText_GetFontSize)(text, i)
                    } else {
                        0.
                    };
                visit(ch, bounds, size);
            }
        }
        true
    }
    pub fn objects(&self, limit: i32, mut visit: impl FnMut(i32, [f32; 4]) -> bool) {
        let api = self.doc.api;
        unsafe {
            for i in 0..(api.FPDFPage_CountObjects)(self.handle.0).min(limit) {
                let obj = (api.FPDFPage_GetObject)(self.handle.0, i);
                if obj.is_null() {
                    continue;
                }
                let kind = (api.FPDFPageObj_GetType)(obj);
                if !matches!(kind, 2 | 3 | 5) {
                    continue;
                }
                let (mut l, mut b, mut r, mut t) = (0., 0., 0., 0.);
                if (api.FPDFPageObj_GetBounds)(obj, &mut l, &mut b, &mut r, &mut t) != 0
                    && [l, b, r, t].into_iter().all(f32::is_finite)
                    && !visit(kind, [l, b, r, t])
                {
                    break;
                }
            }
        }
    }
    pub fn links(&self) -> Vec<Link> {
        self.read_links(true)
    }

    pub fn read_links(&self, include_uris: bool) -> Vec<Link> {
        let (api, doc) = (self.doc.api, self.doc.handle.0);
        let mut links = Vec::new();
        let mut pos = 0;
        let mut uri = [0; 4096];
        // Enumerate internal destinations and URIs only. Never execute actions.
        unsafe {
            for _ in 0..4096 {
                let mut link = null_mut();
                if (api.FPDFLink_Enumerate)(self.handle.0, &mut pos, &mut link) == 0
                    || link.is_null()
                {
                    break;
                }
                let mut rect = Rect::default();
                if (api.FPDFLink_GetAnnotRect)(link, &mut rect) == 0 {
                    continue;
                }
                let action = (api.FPDFLink_GetAction)(link);
                let mut dest = (api.FPDFLink_GetDest)(doc, link);
                let mut target = None;
                if !action.is_null() {
                    match (api.FPDFAction_GetType)(action) {
                        1 => dest = (api.FPDFAction_GetDest)(doc, action),
                        3 if include_uris => {
                            let n = (api.FPDFAction_GetURIPath)(
                                doc,
                                action,
                                uri.as_mut_ptr(),
                                uri.len() as c_ulong,
                            ) as usize;
                            if n > 1 && n <= uri.len() {
                                target = String::from_utf8(uri[..n - 1].to_vec()).ok();
                            }
                        }
                        _ => {}
                    }
                }
                if !dest.is_null() {
                    let n = (api.FPDFDest_GetDestPageIndex)(doc, dest);
                    if n >= 0 && (n as usize) < self.doc.count {
                        target = Some(format!("#{n}"));
                    }
                }
                if let Some(target) = target {
                    links.push((
                        rect.left,
                        self.height - rect.top,
                        rect.right,
                        self.height - rect.bottom,
                        target,
                    ));
                }
            }
        }
        links
    }
}

#[test]
fn file_callback_reads_the_requested_range_or_fails() {
    let path = std::env::current_exe().unwrap();
    let f = File::open(&path).unwrap();
    let context = std::ptr::from_ref(&f).cast_mut().cast();
    let mut buf = [0; 8];
    let mut expected = [0; 12];
    File::open(path).unwrap().read_exact(&mut expected).unwrap();
    // SAFETY: this test owns both the file and the writable output buffer.
    unsafe {
        assert_eq!(read_block(context, 4, buf.as_mut_ptr(), 8), 1);
        assert_eq!(buf, &expected[4..]);
        assert_eq!(read_block(context, 0, null_mut(), 8), 0);
        assert_eq!(
            read_block(
                context,
                f.metadata().unwrap().len() as c_ulong,
                buf.as_mut_ptr(),
                1
            ),
            0
        );
    }
}
