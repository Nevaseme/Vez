// SPDX-License-Identifier: GPL-3.0-or-later
//! Asynchronous, bounded client for the local vez-pdf worker.
//! Send one request at a time. Dispose of both pipes on error or cancellation.
//! The host owns process startup, cancellation, idle lifetime and file checks.
use anyhow::{Result, ensure};
use futures::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use std::ops::Range;

pub const STRIP_ROWS: usize = 256;
const MAX_META: usize = 16 << 20;
const MAX_IMAGE: usize = 64 << 20;

#[derive(Debug)]
pub struct Reply {
    /// Page metadata, search hits or inspection findings, encoded as UTF-8 JSON.
    pub metadata: Vec<u8>,
    /// Raw BGRA in top-down order. Strip requests return at most 256 rows per chunk.
    pub pixels: Vec<Vec<u8>>,
}

#[derive(Debug)]
pub enum Request<'a> {
    /// Zero-based page index. Width zero reads the text map without pixels.
    Page {
        index: usize,
        width: u32,
        dark: bool,
        rows: Option<Range<usize>>,
    },
    Search(&'a str),
    Inspect,
}

impl Request<'_> {
    pub fn is_strip(&self) -> bool {
        matches!(self, Self::Page { rows: Some(_), .. })
    }

    /// Supply the PDF bytes only for a worker opened on "-" (unsaved document).
    /// A file-backed worker reopens the same file for each request.
    pub async fn exchange(
        &self,
        writer: &mut (impl AsyncWrite + Unpin),
        reader: &mut (impl AsyncRead + Unpin),
        input: Option<&[u8]>,
    ) -> Result<Reply> {
        if let Some(pdf) = input {
            ensure!((5..=256 << 20).contains(&pdf.len()), "Invalid PDF size");
        }
        let mut header = [0u8; 17];
        let mut len = 9;
        let mut width = 0;
        let mut query = None;
        match self {
            Self::Page {
                index,
                width: w,
                dark,
                rows,
            } => {
                width = *w;
                ensure!(width <= 3072, "Invalid PDF resolution");
                header[1..5].copy_from_slice(&u32::try_from(*index)?.to_le_bytes());
                header[5..9].copy_from_slice(&width.to_le_bytes());
                if let Some(range) = rows {
                    ensure!(
                        input.is_none()
                            && width > 0
                            && range.start < range.end
                            && range.end <= 16384,
                        "Invalid PDF strip"
                    );
                    header[0] = if *dark { 5 } else { 4 };
                    header[9..13].copy_from_slice(&(range.start as u32).to_le_bytes());
                    header[13..].copy_from_slice(&(range.end as u32).to_le_bytes());
                    len = 17;
                } else if *dark && width > 0 {
                    header[0] = 3;
                }
            }
            Self::Search(text) => {
                ensure!((1..=16 * 1024).contains(&text.len()), "Invalid PDF search");
                header[0] = 1;
                query = Some(text.as_bytes());
            }
            Self::Inspect => header[0] = 2,
        }
        writer.write_all(&header[..len]).await?;
        for bytes in input.into_iter().chain(query) {
            writer
                .write_all(&(bytes.len() as u32).to_le_bytes())
                .await?;
            writer.write_all(bytes).await?;
        }
        writer.flush().await?;

        let mut size = [0u8; 4];
        reader.read_exact(&mut size).await?;
        let size = u32::from_le_bytes(size) as usize;
        let (json_len, image_len) = if matches!(self, Self::Page { .. }) {
            let limit = 4 + MAX_META + if width > 0 { MAX_IMAGE } else { 0 };
            ensure!((5..=limit).contains(&size), "Invalid PDF response size");
            let mut length = [0; 4];
            reader.read_exact(&mut length).await?;
            let n = u32::from_le_bytes(length) as usize;
            (n, bitmap_len(size, n, width)?)
        } else {
            ensure!((1..=MAX_META).contains(&size), "Invalid PDF response size");
            (size, 0)
        };
        let mut metadata = vec![0; json_len];
        reader.read_exact(&mut metadata).await?;
        // Allocate each final strip once, without a temporary full-page buffer.
        let mut pixels = Vec::new();
        if image_len > 0 {
            let chunk = if self.is_strip() {
                width as usize * 4 * STRIP_ROWS
            } else {
                image_len
            };
            for start in (0..image_len).step_by(chunk) {
                let mut part = vec![0; chunk.min(image_len - start)];
                reader.read_exact(&mut part).await?;
                pixels.push(part);
            }
        }
        Ok(Reply { metadata, pixels })
    }
}

fn bitmap_len(total: usize, metadata: usize, width: u32) -> Result<usize> {
    ensure!(
        (1..=MAX_META).contains(&metadata) && total >= 4 + metadata,
        "Invalid PDF header"
    );
    let bytes = total - 4 - metadata;
    let stride = width as usize * 4;
    ensure!(
        bytes <= MAX_IMAGE
            && if stride == 0 {
                bytes == 0
            } else {
                bytes > 0 && bytes.is_multiple_of(stride) && bytes / stride <= 16384
            },
        "Invalid PDF bitmap"
    );
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_frame_checks_lengths_before_allocating_pixels() {
        assert_eq!(
            bitmap_len(4 + 20 + 900 * 1200 * 4, 20, 900).unwrap(),
            900 * 1200 * 4
        );
        assert_eq!(bitmap_len(24, 20, 0).unwrap(), 0);
        for (total, metadata, width) in [
            (3, 20, 0),
            (24, 21, 0),
            (24, 20, 512),
            (25, 20, 0),
            (27, 20, 4),
            (24 + 4 * 16385, 20, 1),
            (80 * 1024 * 1024, 20, 512),
            (17 * 1024 * 1024 + 4, 17 * 1024 * 1024, 0),
            (16, usize::MAX, 1),
            (8, 0, 1),
        ] {
            assert!(bitmap_len(total, metadata, width).is_err());
        }
    }

    use futures::{executor::block_on, io::Cursor};

    #[test]
    fn strip_pages_decode_in_place_and_preserve_the_next_response() -> Result<()> {
        let bytes = 4 * (STRIP_ROWS + 1);
        let mut reply = Vec::from(((6 + bytes) as u32).to_le_bytes());
        reply.extend_from_slice(b"\x02\0\0\0[]");
        reply.extend(vec![7u8; bytes]);
        reply.extend_from_slice(b"\x02\0\0\0[]");
        let mut reader = Cursor::new(reply);
        let mut output = Vec::new();
        let frame = Request::Page {
            index: 3,
            width: 1,
            dark: true,
            rows: Some(0..257),
        };
        let page = block_on(frame.exchange(&mut output, &mut reader, None))?;
        assert_eq!(output, [5, 3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0]);
        assert_eq!(page.metadata, b"[]");
        assert_eq!(page.pixels, [vec![7; 1024], vec![7; 4]]);
        let hit = block_on(Request::Inspect.exchange(&mut output, &mut reader, None))?;
        assert_eq!(hit.metadata, b"[]");
        assert!(hit.pixels.is_empty());
        assert_eq!(&output[17..], &[2, 0, 0, 0, 0, 0, 0, 0, 0]);
        Ok(())
    }

    #[test]
    fn search_frames_count_unicode_bytes_and_reject_bad_replies() -> Result<()> {
        let mut output = Vec::new();
        let mut reader = Cursor::new(b"\x02\0\0\0[]");
        let request = Request::Search("語");
        block_on(request.exchange(&mut output, &mut reader, Some(b"%PDF-")))?;
        assert_eq!(&output[..9], &[1, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&output[9..22], b"\x05\0\0\0%PDF-\x03\0\0\0");
        assert_eq!(&output[22..], "語".as_bytes());
        for data in [b"\x05\0\0\0x".as_slice(), b"\x01\0\0\x01", b"\0\0\0\0"] {
            let mut reader = Cursor::new(data);
            assert!(block_on(request.exchange(&mut output, &mut reader, None)).is_err());
        }
        Ok(())
    }

    #[test]
    fn malformed_requests_do_not_begin_a_frame() {
        let mut output = Vec::new();
        let mut input = Cursor::new(Vec::new());
        let strip = Request::Page {
            index: 0,
            width: 256,
            dark: false,
            rows: Some(0..256),
        };
        for request in [
            Request::Page {
                index: 0,
                width: 3073,
                dark: false,
                rows: None,
            },
            Request::Page {
                index: 0,
                width: 80,
                dark: false,
                rows: Some(30..30),
            },
            Request::Search(""),
            Request::Search(&"a".repeat(16385)),
        ] {
            assert!(block_on(request.exchange(&mut output, &mut input, None)).is_err());
        }
        assert!(block_on(strip.exchange(&mut output, &mut input, Some(b"%PDF-"))).is_err());
        assert!(output.is_empty());
    }
}
