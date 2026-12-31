// SPDX-License-Identifier: GPL-3.0-or-later
//! Bounded, in-memory image conversion. Only the caller can persist a copy.
use anyhow::{Result, ensure};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage, imageops};
use std::{
    fs::File,
    io::{Cursor, Read},
    path::Path,
};

const LIMIT: u64 = 64 << 20;
const EDGE: u32 = 8192;

pub struct Photo {
    original: DynamicImage,
    pub size: usize,
    pub jpeg: bool,
}

pub struct CopyImage {
    pub bytes: Vec<u8>,
    pub preview: RgbaImage,
    pub height: u32,
}

fn decode(bytes: &[u8]) -> Result<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    ensure!(
        matches!(
            reader.format(),
            Some(
                ImageFormat::Png
                    | ImageFormat::Jpeg
                    | ImageFormat::Bmp
                    | ImageFormat::Tiff
                    | ImageFormat::WebP
            )
        ),
        "Choose a PNG, JPEG, BMP, TIFF or WebP image."
    );
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(EDGE);
    limits.max_image_height = Some(EDGE);
    limits.max_alloc = Some(LIMIT);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    ensure!(
        (1..=EDGE).contains(&w)
            && (1..=EDGE).contains(&h)
            && decoder.total_bytes() <= LIMIT
            && u64::from(w) * u64::from(h) * 4 <= LIMIT,
        "Decoded image exceeds 8192 px or 64 MiB."
    );
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

impl Photo {
    pub fn open(path: &Path) -> Result<Self> {
        ensure!(path.is_file(), "Expected an image file.");
        let mut bytes = Vec::new();
        File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
        Self::from_bytes(&bytes)
    }

    /// Decode an image already read through the host's file access checks.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() as u64 <= LIMIT, "Image exceeds 64 MiB.");
        Ok(Self {
            original: decode(bytes)?,
            size: bytes.len(),
            jpeg: image::guess_format(bytes)? == ImageFormat::Jpeg,
        })
    }

    pub fn width(&self) -> u32 {
        self.original.width()
    }

    pub fn convert(&self, width: u32, quality: Option<u8>) -> Result<CopyImage> {
        ensure!(
            (1..=self.width()).contains(&width),
            "Width must be between 1 and {} px.",
            self.width()
        );
        let height = ((self.original.height() * width + self.width() / 2) / self.width()).max(1);
        let resized;
        let img = if width == self.width() {
            &self.original
        } else {
            resized = self
                .original
                .resize_exact(width, height, imageops::FilterType::Triangle);
            &resized
        };
        let mut bytes = Vec::new();
        if let Some(q) = quality {
            ensure!((1..=100).contains(&q), "JPEG quality must be 1–100.");
            // JPEG has no alpha. Composite against the white page, not black.
            let mut rgb = img.to_rgb8();
            if img.color().has_alpha() {
                use image::GenericImageView;
                for (x, y, pixel) in rgb.enumerate_pixels_mut() {
                    let a = u16::from(img.get_pixel(x, y)[3]);
                    for channel in &mut pixel.0 {
                        *channel = ((u16::from(*channel) * a + 255 * (255 - a) + 127) / 255) as u8;
                    }
                }
            }
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, q).encode_image(&rgb)?;
        } else {
            img.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)?;
        }
        ensure!(bytes.len() as u64 <= LIMIT, "Output exceeds 64 MiB.");
        let mut preview = RgbaImage::new(360, 166);
        let thumb = |image: &DynamicImage| image.thumbnail(178, 166).to_rgba8();
        let before = thumb(&self.original);
        let after = if quality.is_some() {
            thumb(&decode(&bytes)?)
        } else {
            thumb(img)
        };
        for (x, sample) in [(0, before), (182, after)] {
            imageops::replace(
                &mut preview,
                &sample,
                x + i64::from((178 - sample.width()) / 2),
                i64::from((166 - sample.height()) / 2),
            );
        }
        Ok(CopyImage {
            bytes,
            preview,
            height,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convert_copy_preserves_source_and_checks_limits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.png");
        RgbaImage::new(40, 20).save(&path)?;
        let original = std::fs::read(&path)?;
        let photo = Photo::open(&path)?;
        assert!(!photo.jpeg);
        assert_eq!(photo.size, original.len());
        let png = photo.convert(20, None)?;
        assert_eq!(png.height, 10);
        assert_eq!(png.preview.dimensions(), (360, 166));
        assert_eq!(decode(&png.bytes)?.width(), 20);
        for q in [1, 100] {
            let jpg = photo.convert(40, Some(q))?;
            assert_eq!(image::guess_format(&jpg.bytes)?, ImageFormat::Jpeg);
            assert!(decode(&jpg.bytes)?.to_rgb8().get_pixel(0, 0)[0] > 240);
        }
        assert!(photo.convert(0, None).is_err());
        assert!(photo.convert(41, None).is_err());
        assert!(photo.convert(20, Some(0)).is_err());
        assert!(photo.convert(20, Some(101)).is_err());
        assert_eq!(std::fs::read(&path)?, original);
        RgbaImage::new(8193, 1).save(&path)?;
        assert!(Photo::open(&path).is_err());
        assert!(decode(b"not a picture").is_err());
        Ok(())
    }
}
