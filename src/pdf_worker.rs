// SPDX-License-Identifier: GPL-3.0-or-later
//! One short-lived process per active PDF reader. Requests share a library,
//! never a document, bitmap or open file. The parent closes stdin on idle.
mod pdf_engine;
mod pdf_inspect;
mod pdf_render;

use anyhow::{Context, Result, ensure};
use pdf_engine::{Document, Engine, Page};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

const MAX_META: usize = 16 * 1024 * 1024;
const MAX_MEMORY_PDF: usize = 256 * 1024 * 1024;

fn number(input: &mut (impl Read + ?Sized)) -> Result<usize> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes) as usize)
}
fn payload(input: &mut (impl Read + ?Sized), max: usize) -> Result<Vec<u8>> {
    let size = number(input)?;
    ensure!((1..=max).contains(&size), "Invalid payload size");
    let mut data = vec![0; size];
    input.read_exact(&mut data)?;
    Ok(data)
}

#[derive(PartialEq)]
struct Key {
    index: usize,
    dark: bool,
    length: u64,
    modified: SystemTime,
}
#[derive(Default)]
struct Cache {
    key: Option<Key>,
    header: Vec<u8>,
}

fn metadata(page: &Page<'_>, count: usize, dark: bool, strip: bool) -> Result<Vec<u8>> {
    let (w, h) = (page.width, page.height);
    let mut text = Vec::new();
    let rounded = |n: f64| (n * 100.).round_ties_even() / 100.;
    page.glyphs(false, |c, [l, b, r, t], _| {
        text.push((
            c,
            rounded(l),
            rounded(h as f64 - t),
            rounded(r),
            rounded(h as f64 - b),
        ));
    });
    let links = page.links();
    let mut images = Vec::new();
    if dark {
        page.objects(100_000, |kind, [l, b, r, t]| {
            if kind == 3 {
                images.push([l, h - t, r, h - b]);
            }
            images.len() < 512
        });
    }
    let data = if dark || strip {
        serde_json::to_vec(&(count, w, h, text, links, images))?
    } else {
        serde_json::to_vec(&(count, w, h, text, links))?
    };
    ensure!(data.len() <= MAX_META, "PDF text map too large");
    Ok(data)
}

struct Frame {
    index: usize,
    width: usize,
    dark: bool,
    rows: Option<(usize, usize)>,
}

impl Frame {
    fn write(
        &self,
        doc: &Document<'_>,
        cache: &mut Cache,
        key: Option<Key>,
        out: &mut impl Write,
    ) -> Result<()> {
        let pg = doc.page(self.index)?;
        let width = self.width;
        let height = (width as f64 * pg.height as f64 / pg.width as f64).ceil() as usize;
        ensure!(width <= 3072 && height <= 16384, "Invalid PDF resolution");
        let (top, end) = if let Some((mut start, end)) = self.rows {
            ensure!(height > 0 && start < end && end <= 16384, "Invalid strip");
            if start >= height {
                start = (height - 1) / 256 * 256;
            }
            (start, end.min(height))
        } else {
            (0, height)
        };
        let fresh;
        let header = if key.is_some() && key == cache.key {
            &cache.header
        } else {
            fresh = metadata(&pg, doc.count, self.dark, self.rows.is_some())?;
            if key.is_some() && fresh.len() <= 512 * 1024 {
                cache.key = key;
                cache.header = fresh;
                &cache.header
            } else {
                &fresh
            }
        };
        let pixels = if width == 0 {
            Vec::new()
        } else {
            pg.render(width, height, top, end, true)?
        };
        let tail = if self.rows.is_some() {
            format!(",{height},{top}]")
        } else {
            String::new()
        };
        let prefix = header.len() - usize::from(self.rows.is_some());
        let len = prefix + tail.len();
        ensure!(len <= MAX_META, "Invalid PDF metadata length");
        out.write_all(&u32::try_from(4 + len + pixels.len())?.to_le_bytes())?;
        out.write_all(&(len as u32).to_le_bytes())?;
        out.write_all(&header[..prefix])?;
        out.write_all(tail.as_bytes())?;
        out.write_all(&pixels)?;
        Ok(())
    }
}

// Keep one original glyph per scalar, including non-BMP symbols. Avoid
// multi-character expansions (e.g. sharp S) that change selection offsets.
fn upper(c: char) -> char {
    let mut chars = c.to_uppercase();
    let first = chars.next().unwrap_or(c);
    if chars.next().is_none() { first } else { c }
}

// Some PDFs map a non-BMP symbol to two separate UTF-16 glyphs. Give
// both glyphs the same byte offset so search, selection and annotations
// still refer to the original text map, including after the pair.
fn push_scalar(line: &mut String, pending: &mut Option<u32>, code: u32) -> usize {
    if let Some(high) = pending.take() {
        if (0xdc00..=0xdfff).contains(&code) {
            let _ = line.pop(); // provisional replacement for the high surrogate
            let offset = line.len();
            let scalar = 0x10000 + ((high - 0xd800) << 10) + (code - 0xdc00);
            line.push(upper(
                char::from_u32(scalar).unwrap_or(char::REPLACEMENT_CHARACTER),
            ));
            return offset;
        }
    }
    let offset = line.len();
    if (0xd800..=0xdbff).contains(&code) {
        *pending = Some(code);
    }
    line.push(upper(
        char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER),
    ));
    offset
}

fn search(doc: &Document<'_>, query: &str) -> Result<Vec<u8>> {
    let needle: String = query.chars().map(upper).collect();
    ensure!(!needle.is_empty(), "Empty query");
    let mut hits = Vec::new();
    let mut line = String::new();
    let mut glyphs = Vec::new();
    for index in 0..doc.count {
        let Ok(pg) = doc.page(index) else { continue };
        glyphs.clear();
        line.clear();
        let h = pg.height as f64;
        let mut pending = None;
        pg.glyphs(false, |c, [l, b, r, t], _| {
            let offset = push_scalar(&mut line, &mut pending, c);
            glyphs.push((offset, [l, h - t, r, h - b]));
        });
        for (offset, _) in line.match_indices(&needle) {
            let start = glyphs.partition_point(|(byte, _)| *byte < offset);
            let end = glyphs.partition_point(|(byte, _)| *byte < offset + needle.len());
            let mut bounds = glyphs[start].1;
            for (_, r) in &glyphs[start + 1..end] {
                bounds[0] = bounds[0].min(r[0]);
                bounds[1] = bounds[1].min(r[1]);
                bounds[2] = bounds[2].max(r[2]);
                bounds[3] = bounds[3].max(r[3]);
            }
            hits.push((
                index,
                start,
                end,
                glyphs[start].1[0],
                glyphs[start].1[1],
                bounds,
            ));
            if hits.len() == 5000 {
                return Ok(serde_json::to_vec(&hits)?);
            }
        }
    }
    Ok(serde_json::to_vec(&hits)?)
}

fn open(path: &Path) -> Result<File> {
    ensure!(path.is_absolute(), "Select a local PDF");
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::{
            os::windows::fs::OpenOptionsExt,
            path::{Component, Prefix},
        };
        ensure!(
            matches!(path.components().next(),Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)|Prefix::VerbatimDisk(_))),
            "Select a local PDF"
        );
        // Share read/delete so an atomic PDF export can replace the file.
        options.share_mode(1 | 4).custom_flags(0x10000000);
    }
    Ok(options.open(path)?)
}

fn figure_frames(doc: &Document<'_>, token: &str) -> Result<Vec<u8>> {
    ensure!(
        !token.is_empty()
            && token.len() <= 64
            && token.bytes().all(|c| c.is_ascii_hexdigit())
            && doc.count <= 10000,
        "Invalid layout request"
    );
    let prefix = format!("https://vez.invalid/{token}/");
    let mut frames = std::collections::BTreeMap::<usize, [f32; 8]>::new();
    for i in 0..doc.count {
        let page = doc.page(i)?;
        for (x, y, r, b, url) in page.links() {
            let Some(k) = url
                .strip_prefix(&prefix)
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|n| *n < 4096)
            else {
                continue;
            };
            let rect = frames.entry(k).or_insert([
                k as f32,
                i as f32,
                x,
                y,
                r,
                b,
                page.width as f32,
                page.height as f32,
            ]);
            if rect[1] != i as f32 {
                rect[1] = -1.;
                continue;
            }
            rect[2] = rect[2].min(x);
            rect[3] = rect[3].min(y);
            rect[4] = rect[4].max(r);
            rect[5] = rect[5].max(b);
        }
    }
    Ok(serde_json::to_vec(
        &frames
            .into_values()
            .filter(|rect| rect[1] >= 0.)
            .collect::<Vec<_>>(),
    )?)
}

fn serve(engine: &Engine, path: PathBuf, mut input: impl Read, mut out: impl Write) -> Result<()> {
    let from_memory = path == Path::new("-");
    let mut cache = Cache::default();
    let mut kind = [0u8];
    while input.read(&mut kind)? != 0 {
        let kind = kind[0];
        ensure!(
            kind <= 3 || (!from_memory && matches!(kind, 4 | 5 | 6)),
            "Unsupported request"
        );
        let frame = Frame {
            index: number(&mut input)?,
            width: number(&mut input)?,
            dark: matches!(kind, 3 | 5),
            rows: if matches!(kind, 4 | 5) {
                Some((number(&mut input)?, number(&mut input)?))
            } else {
                None
            },
        };
        let mut dispatch =
            |doc: &Document<'_>, key: Option<Key>, input: &mut dyn Read| -> Result<()> {
                let data = match kind {
                    1 => search(doc, std::str::from_utf8(&payload(input, 16 * 1024)?)?)?,
                    2 => pdf_inspect::inspect(doc)?,
                    6 => figure_frames(doc, std::str::from_utf8(&payload(input, 64)?)?)?,
                    _ => return frame.write(doc, &mut cache, key, &mut out),
                };
                ensure!(data.len() <= MAX_META, "PDF response too large");
                out.write_all(&(data.len() as u32).to_le_bytes())?;
                out.write_all(&data)?;
                Ok(())
            };
        if from_memory {
            let data = payload(&mut input, MAX_MEMORY_PDF)?;
            ensure!(data.len() > 4, "Missing PDF");
            let doc = engine.from_memory(&data)?;
            dispatch(&doc, None, &mut input)?;
        } else {
            let file = open(&path)?;
            let meta = file.metadata()?;
            ensure!(meta.is_file(), "Select a PDF file");
            let key = if frame.rows.is_some() {
                meta.modified().ok().map(|modified| Key {
                    index: frame.index,
                    dark: frame.dark,
                    length: meta.len(),
                    modified,
                })
            } else {
                None
            };
            engine.with_file(&file, meta.len(), |doc| dispatch(doc, key, &mut input))?;
        }
        out.flush()?;
    }
    Ok(())
}

// One short-lived request for the visible group only. Keep raw BGRA out
// of JSON and avoid opening or rendering the rest of a long document.
fn thumbnails(engine: &Engine, source: &Path, start: usize, mut out: impl Write) -> Result<()> {
    let mut data = Vec::new();
    let header = pdf_engine::report::with_file(engine, source, |doc| {
        ensure!((1..=doc.count).contains(&start), "Invalid thumbnail page");
        let mut items = Vec::new();
        for i in (start - 1..doc.count).take(4) {
            let page = doc.page(i)?;
            let scale = (192.0 / page.width).min(248.0 / page.height);
            let w = ((page.width * scale).round() as usize).clamp(1, 192);
            let h = ((page.height * scale).round() as usize).clamp(1, 248);
            data.extend(page.render(w, h, 0, h, true)?);
            items.push((w, h, pdf_inspect::summary(&page)?));
        }
        Ok(serde_json::json!({"pages":doc.count, "items":items}))
    })?;
    out.write_all(&(header.len() as u32).to_le_bytes())?;
    out.write_all(&header)?;
    out.write_all(&data)?;
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    if mode.as_deref() == Some(std::ffi::OsStr::new("pdf-thumbnails")) {
        let source = PathBuf::from(args.next().context("Missing PDF source")?);
        let start = args
            .next()
            .and_then(|n| n.to_str()?.parse().ok())
            .context("Missing first page")?;
        ensure!(args.next().is_none(), "Unexpected argument");
        return thumbnails(&Engine::load()?, &source, start, io::stdout().lock());
    }
    let render = mode.as_deref() == Some(std::ffi::OsStr::new("pdf-render"));
    if render || mode.as_deref() == Some(std::ffi::OsStr::new("pdf-quotes")) {
        let source = PathBuf::from(args.next().context("Missing PDF source")?);
        ensure!(args.next().is_none(), "Unexpected argument");
        let mut data = Vec::new();
        io::stdin()
            .lock()
            .take((1 << 20) + 1)
            .read_to_end(&mut data)?;
        ensure!(data.len() <= 1 << 20, "PDF request exceeds 1 MiB.");
        let request = serde_json::from_slice(&data)?;
        let report = pdf_engine::report::with_file(&Engine::load()?, &source, |doc| {
            if render {
                pdf_render::write(doc, &request)
            } else {
                pdf_engine::quotes::inspect(doc, &request)
            }
        })?;
        return Ok(io::stdout().lock().write_all(&report)?);
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new("pdf-report")) {
        let source = PathBuf::from(args.next().context("Missing PDF source")?);
        let kind = args.next().context("Missing report type")?;
        ensure!(args.next().is_none(), "Unexpected argument");
        let report = pdf_engine::report::read(
            &Engine::load()?,
            &source,
            kind.to_str().context("Invalid report type")?,
        )?;
        let mut out = io::stdout().lock();
        out.write_all(&report)?;
        return Ok(out.write_all(b"\n")?);
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new("pdf-annotate")) {
        let source = PathBuf::from(args.next().context("Missing PDF source")?);
        let output = PathBuf::from(args.next().context("Missing staging path")?);
        ensure!(args.next().is_none(), "Unexpected argument");
        return pdf_engine::annotations::write(
            &Engine::load()?,
            &source,
            &output,
            io::stdin().lock(),
        );
    }
    ensure!(
        mode.as_deref() == Some(std::ffi::OsStr::new("pdf-worker")),
        "Open a PDF in Vez"
    );
    let path = args.next().context("Missing PDF path")?;
    ensure!(args.next().is_none(), "Unexpected argument");
    serve(
        &Engine::load()?,
        PathBuf::from(path),
        io::stdin().lock(),
        io::BufWriter::new(io::stdout().lock()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_size_is_bounded_and_short_reads_fail() {
        let mut good: &[u8] = &[3, 0, 0, 0, 1, 2, 3, 9];
        assert_eq!(payload(&mut good, 3).unwrap(), [1, 2, 3]);
        assert_eq!(good, [9]);
        for bytes in [
            &[0, 0, 0, 0][..],
            &[4, 0, 0, 0, 1, 2, 3, 4],
            &[2, 0, 0, 0, 1],
            &[1, 0],
        ] {
            assert!(payload(&mut &*bytes, 3).is_err());
        }
    }

    #[test]
    fn search_keeps_one_position_per_glyph() {
        let original = "aβあß🧪";
        let normal: String = original.chars().map(upper).collect();
        assert_eq!(normal, "AΒあß🧪");
        assert_eq!(normal.chars().count(), original.chars().count());
    }

    #[test]
    fn search_preserves_offsets_after_utf16_pairs() {
        let mut line = String::new();
        let mut pending = None;
        let offsets = [0x41, 0xd83e, 0xddea, 0x3042, 0xd800, 0x42]
            .map(|ch| push_scalar(&mut line, &mut pending, ch));
        assert_eq!(line, "A🧪あ�B");
        assert_eq!(offsets, [0, 1, 1, 5, 8, 11]);
    }

    #[test]
    fn only_absolute_document_paths_are_accepted() {
        assert!(open(Path::new("relative.pdf")).is_err());
        #[cfg(windows)]
        assert!(open(Path::new(r"\\server\share\file.pdf")).is_err());
    }
}
