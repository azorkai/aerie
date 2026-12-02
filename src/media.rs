//! Getting a picture ready for upload.
//!
//! Bluesky accepts images up to 1,000,000 bytes. [`prepare_image`] decodes what the user picked,
//! applies the EXIF orientation, strips all metadata (GPS position, camera serial, ...) by
//! re-encoding, scales it down to at most 2000 px and shrinks the JPEG quality until it fits.
//! Small GIF/WebP files are passed through unchanged so animations survive.

use std::io::Cursor;

use anyhow::{Context as _, Result, anyhow, bail};
use image::{DynamicImage, ImageDecoder as _, ImageFormat};

/// Largest blob we send (the limit is 1,000,000; keep a little headroom).
pub const MAX_BLOB_BYTES: usize = 975_000;
const MAX_SIDE: u32 = 2000;
/// Refuse to decode anything larger than this (decompression-bomb guard).
const MAX_DECODE_SIDE: u32 = 12_000;
/// Refuse to read files larger than this from disk.
pub const MAX_FILE_BYTES: u64 = 40 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub data: Vec<u8>,
    pub mime: String,
    pub width: u32,
    pub height: u32,
}

fn decode(bytes: &[u8]) -> Result<(DynamicImage, ImageFormat)> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .context("read picture")?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    let format = reader
        .format()
        .ok_or_else(|| anyhow!("unknown picture format"))?;
    let mut decoder = reader.into_decoder().context("decode picture")?;
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).context("decode picture")?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    Ok((img, format))
}

fn encode_jpeg(img: &DynamicImage, quality: u8) -> Result<Vec<u8>> {
    // JPEG has no alpha: flatten transparency onto white.
    let rgba = img.to_rgba8();
    let mut rgb = image::RgbImage::new(rgba.width(), rgba.height());
    for (x, y, p) in rgba.enumerate_pixels() {
        let a = p.0[3] as u32;
        let mix = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
        rgb.put_pixel(x, y, image::Rgb([mix(p.0[0]), mix(p.0[1]), mix(p.0[2])]));
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(&rgb)
        .context("encode JPEG")?;
    Ok(out)
}

fn encode_png(img: &DynamicImage) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .context("encode PNG")?;
    Ok(out)
}

pub fn prepare_image(bytes: &[u8]) -> Result<Prepared> {
    if bytes.is_empty() {
        bail!("The file is empty.");
    }
    let (img, format) = decode(bytes).map_err(|_| {
        anyhow!("That file is not a picture aerie can read (use PNG, JPEG, GIF or WebP).")
    })?;
    let (w, h) = (img.width(), img.height());

    // Small animated formats are kept byte for byte.
    if matches!(format, ImageFormat::Gif | ImageFormat::WebP) && bytes.len() <= MAX_BLOB_BYTES {
        let mime = if format == ImageFormat::Gif {
            "image/gif"
        } else {
            "image/webp"
        };
        return Ok(Prepared {
            data: bytes.to_vec(),
            mime: mime.into(),
            width: w,
            height: h,
        });
    }

    let mut img = img;
    if w.max(h) > MAX_SIDE {
        img = img.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Lanczos3);
    }

    // Screenshots and graphics: PNG when it fits, keeps text sharp and transparency.
    if format == ImageFormat::Png {
        let png = encode_png(&img)?;
        if png.len() <= MAX_BLOB_BYTES {
            return Ok(Prepared {
                data: png,
                mime: "image/png".into(),
                width: img.width(),
                height: img.height(),
            });
        }
    }

    let mut scale_steps = 0;
    loop {
        for q in [90u8, 82, 74, 66, 58, 50] {
            let jpeg = encode_jpeg(&img, q)?;
            if jpeg.len() <= MAX_BLOB_BYTES {
                return Ok(Prepared {
                    data: jpeg,
                    mime: "image/jpeg".into(),
                    width: img.width(),
                    height: img.height(),
                });
            }
        }
        scale_steps += 1;
        if scale_steps > 6 {
            bail!("This picture cannot be made small enough for Bluesky (1 MB limit).");
        }
        let (nw, nh) = (
            ((img.width() as f32 * 0.8) as u32).max(1),
            ((img.height() as f32 * 0.8) as u32).max(1),
        );
        img = img.resize_exact(nw, nh, image::imageops::FilterType::Triangle);
    }
}

/// Reads and prepares a picture from disk.
pub fn prepare_file(path: &std::path::Path) -> Result<Prepared> {
    let meta = std::fs::metadata(path).with_context(|| format!("open {}", path.display()))?;
    if meta.len() > MAX_FILE_BYTES {
        bail!(
            "That file is larger than {} MB.",
            MAX_FILE_BYTES / 1024 / 1024
        );
    }
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    prepare_image(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(w: u32, h: u32) -> image::RgbaImage {
        // Cheap deterministic noise: incompressible enough to exceed 1 MB as PNG and JPEG.
        let mut s = 0x2545_F491_4F6C_DD1Du64;
        image::RgbaImage::from_fn(w, h, |_, _| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            image::Rgba([s as u8, (s >> 8) as u8, (s >> 16) as u8, 255])
        })
    }

    fn encode(img: &image::RgbaImage, f: ImageFormat) -> Vec<u8> {
        let mut out = Vec::new();
        DynamicImage::ImageRgba8(img.clone())
            .write_to(&mut Cursor::new(&mut out), f)
            .unwrap();
        out
    }

    #[test]
    fn small_png_stays_png() {
        let png = encode(
            &image::RgbaImage::from_pixel(40, 20, image::Rgba([10, 20, 30, 255])),
            ImageFormat::Png,
        );
        let p = prepare_image(&png).unwrap();
        assert_eq!(p.mime, "image/png");
        assert_eq!((p.width, p.height), (40, 20));
        assert!(p.data.len() <= MAX_BLOB_BYTES);
    }

    #[test]
    fn large_images_are_scaled_and_fit_the_blob_limit() {
        let big = encode(&noise(2600, 1300), ImageFormat::Png);
        assert!(big.len() > MAX_BLOB_BYTES * 3);
        let p = prepare_image(&big).unwrap();
        assert_eq!(p.mime, "image/jpeg");
        assert!(p.data.len() <= MAX_BLOB_BYTES, "{} bytes", p.data.len());
        assert!(p.width.max(p.height) <= MAX_SIDE);
        // The result is a valid picture of the reported size.
        let back = image::load_from_memory(&p.data).unwrap();
        assert_eq!((back.width(), back.height()), (p.width, p.height));
    }

    #[test]
    fn jpeg_metadata_is_dropped_by_reencoding() {
        // A JPEG with a fake EXIF APP1 segment right after SOI.
        let plain = encode_jpeg(&DynamicImage::ImageRgba8(noise(30, 30)), 90).unwrap();
        let mut with_exif = vec![0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x0E];
        with_exif.extend_from_slice(b"Exif\0\0SECRET");
        with_exif.extend_from_slice(&plain[2..]);
        let p = prepare_image(&with_exif).unwrap();
        assert!(!p.data.windows(6).any(|w| w == b"SECRET"));
        assert_eq!(p.mime, "image/jpeg");
    }

    #[test]
    fn small_gif_is_passed_through() {
        let mut out = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut out);
            enc.encode_frame(image::Frame::new(image::RgbaImage::from_pixel(
                8,
                8,
                image::Rgba([255, 0, 0, 255]),
            )))
            .unwrap();
        }
        let p = prepare_image(&out).unwrap();
        assert_eq!(p.mime, "image/gif");
        assert_eq!(p.data, out);
    }

    #[test]
    fn transparency_is_flattened_onto_white_for_jpeg() {
        let img = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            4,
            4,
            image::Rgba([0, 0, 0, 0]),
        ));
        let jpeg = encode_jpeg(&img, 95).unwrap();
        let back = image::load_from_memory(&jpeg).unwrap().to_rgb8();
        assert!(back.get_pixel(1, 1).0.iter().all(|c| *c > 240));
    }

    #[test]
    fn garbage_and_empty_input_are_rejected_with_a_readable_error() {
        let e = prepare_image(b"definitely not a picture").unwrap_err();
        assert!(e.to_string().contains("not a picture"), "{e}");
        assert!(prepare_image(b"").is_err());
    }
}
