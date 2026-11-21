//! Image thumbnails with pure-Rust decoders: the picture shrunk to fit a
//! size bucket (never enlarged), turned upright by its Exif orientation and
//! encoded as JPEG, or as lossless WebP when it has transparency.
//!
//! A decoder is handed hostile bytes, so the work is bounded before it
//! starts: the source file may not exceed a byte limit, and the dimensions
//! the header claims are checked (and the decoder's allocation limited)
//! before any pixel is decoded, so a few bytes that claim billions of pixels
//! cost nothing.
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageReader, Limits};
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};

/// The sizes a thumbnail may be asked for: the longest side in pixels.
pub const THUMBNAIL_BUCKETS: [u32; 3] = [128, 256, 512];

/// Bounds on what `thumbnail` will decode.
#[derive(Clone, Copy, Debug)]
pub struct ThumbnailLimits {
    /// Source files larger than this are not decoded (formats here decode
    /// the whole image, so the file size bounds the work).
    pub max_source_bytes: u64,
    /// Pixels the header may claim (width times height).
    pub max_pixels: u64,
    /// Longest side the header may claim.
    pub max_side: u32,
    /// Bytes the decoder may allocate.
    pub max_alloc: u64,
}

impl Default for ThumbnailLimits {
    fn default() -> Self {
        ThumbnailLimits {
            max_source_bytes: 64 << 20,
            max_pixels: 64_000_000,
            max_side: 20_000,
            max_alloc: 512 << 20,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbnailFormat {
    WebP,
    Jpeg,
}

impl ThumbnailFormat {
    pub fn content_type(self) -> &'static str {
        match self {
            ThumbnailFormat::WebP => "image/webp",
            ThumbnailFormat::Jpeg => "image/jpeg",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Thumbnail {
    pub bytes: Vec<u8>,
    pub format: ThumbnailFormat,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbnailError {
    /// Not an image this build can decode.
    Unsupported,
    /// Over a limit: the source is too big, or its header claims too many
    /// pixels.
    TooLarge,
    /// The decoder rejected the data.
    Corrupt,
}

/// A thumbnail of the image in `source` whose longest side is at most
/// `bucket` (the image keeps its size when it already fits).
pub fn thumbnail<R: Read + Seek>(
    mut source: R,
    bucket: u32,
    limits: &ThumbnailLimits,
) -> Result<Thumbnail, ThumbnailError> {
    let length = source
        .seek(SeekFrom::End(0))
        .map_err(|_| ThumbnailError::Corrupt)?;
    if length > limits.max_source_bytes {
        return Err(ThumbnailError::TooLarge);
    }
    source
        .seek(SeekFrom::Start(0))
        .map_err(|_| ThumbnailError::Corrupt)?;
    let reader = ImageReader::new(BufReader::new(source))
        .with_guessed_format()
        .map_err(|_| ThumbnailError::Corrupt)?;
    if reader.format().is_none() {
        return Err(ThumbnailError::Unsupported);
    }
    let mut decoder = reader.into_decoder().map_err(decode_error)?;
    let (width, height) = decoder.dimensions();
    if width.max(height) > limits.max_side
        || u64::from(width) * u64::from(height) > limits.max_pixels
        // some decoders do not enforce the allocation limit themselves
        || decoder.total_bytes() > limits.max_alloc
    {
        return Err(ThumbnailError::TooLarge);
    }
    let mut decode_limits = Limits::default();
    decode_limits.max_image_width = Some(limits.max_side);
    decode_limits.max_image_height = Some(limits.max_side);
    decode_limits.max_alloc = Some(limits.max_alloc);
    decoder.set_limits(decode_limits).map_err(decode_error)?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    // the bucket is a square, so shrinking before turning gives the same fit
    if img.width() > bucket || img.height() > bucket {
        img = img.thumbnail(bucket, bucket);
    }
    img.apply_orientation(orientation);
    encode(img)
}

fn decode_error(e: image::ImageError) -> ThumbnailError {
    use image::ImageError::*;
    match e {
        Unsupported(_) => ThumbnailError::Unsupported,
        Limits(_) => ThumbnailError::TooLarge,
        _ => ThumbnailError::Corrupt,
    }
}

/// The `image` crate (0.25) writes only lossless WebP, which makes a photo's
/// thumbnail several times larger than the JPEG. So an opaque image becomes a
/// JPEG (quality 80) and only one with transparency a lossless WebP (JPEG has
/// no alpha); if WebP fails the thumbnail falls back to JPEG, dropping alpha.
fn encode(img: DynamicImage) -> Result<Thumbnail, ThumbnailError> {
    let (width, height) = (img.width(), img.height());
    if img.color().has_alpha() {
        let rgba = img.to_rgba8();
        let mut out = Vec::new();
        let webp = image::codecs::webp::WebPEncoder::new_lossless(&mut out).write_image(
            rgba.as_raw(),
            width,
            height,
            image::ExtendedColorType::Rgba8,
        );
        if webp.is_ok() {
            return Ok(Thumbnail {
                bytes: out,
                format: ThumbnailFormat::WebP,
                width,
                height,
            });
        }
    }
    let rgb = img.to_rgb8();
    let mut out = Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
        .write_image(rgb.as_raw(), width, height, image::ExtendedColorType::Rgb8)
        .map_err(|_| ThumbnailError::Corrupt)?;
    Ok(Thumbnail {
        bytes: out.into_inner(),
        format: ThumbnailFormat::Jpeg,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageFormat;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(width, height, |x, y| image::Rgb([x as u8, y as u8, 7]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    /// A PNG header that claims `width` x `height` and holds no pixels.
    fn bomb(width: u32, height: u32) -> Vec<u8> {
        let mut ihdr = b"IHDR".to_vec();
        ihdr.extend(width.to_be_bytes());
        ihdr.extend(height.to_be_bytes());
        ihdr.extend([8, 2, 0, 0, 0]);
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |body: &[u8]| {
            let mut crc = flate2::Crc::new();
            crc.update(body);
            out.extend(((body.len() - 4) as u32).to_be_bytes());
            out.extend(body);
            out.extend(crc.sum().to_be_bytes());
        };
        chunk(&ihdr);
        // an empty zlib stream, so the header is followed by image data
        chunk(b"IDAT\x78\x9c\x03\0\0\0\0\x01");
        out
    }

    fn make(
        bytes: Vec<u8>,
        bucket: u32,
        limits: &ThumbnailLimits,
    ) -> Result<Thumbnail, ThumbnailError> {
        thumbnail(Cursor::new(bytes), bucket, limits)
    }

    #[test]
    fn a_header_claiming_too_many_pixels_is_refused_before_decoding() {
        let limits = ThumbnailLimits::default();
        // 4 billion pixels in a few dozen bytes
        assert_eq!(
            make(bomb(65_000, 65_000), 128, &limits).unwrap_err(),
            ThumbnailError::TooLarge
        );
        // within the side limit but over the pixel limit
        assert_eq!(
            make(bomb(19_000, 19_000), 128, &limits).unwrap_err(),
            ThumbnailError::TooLarge
        );
    }

    #[test]
    fn the_decoder_may_not_allocate_beyond_the_limit() {
        let limits = ThumbnailLimits {
            max_alloc: 1000,
            ..ThumbnailLimits::default()
        };
        assert_eq!(
            make(png(100, 100), 128, &limits).unwrap_err(),
            ThumbnailError::TooLarge
        );
    }

    #[test]
    fn a_source_over_the_byte_limit_is_refused() {
        let limits = ThumbnailLimits {
            max_source_bytes: 10,
            ..ThumbnailLimits::default()
        };
        assert_eq!(
            make(png(20, 20), 128, &limits).unwrap_err(),
            ThumbnailError::TooLarge
        );
    }

    #[test]
    fn data_that_is_not_an_image_is_unsupported_and_damage_is_corrupt() {
        let limits = ThumbnailLimits::default();
        assert_eq!(
            make(b"plain words".to_vec(), 128, &limits).unwrap_err(),
            ThumbnailError::Unsupported
        );
        let mut damaged = png(20, 20);
        damaged.truncate(damaged.len() / 2);
        assert_eq!(
            make(damaged, 128, &limits).unwrap_err(),
            ThumbnailError::Corrupt
        );
    }

    #[test]
    fn the_thumbnail_fits_the_bucket_without_enlarging() {
        let limits = ThumbnailLimits::default();
        let t = make(png(400, 100), 128, &limits).unwrap();
        assert_eq!(
            (t.width, t.height, t.format),
            (128, 32, ThumbnailFormat::Jpeg)
        );
        let t = make(png(40, 20), 512, &limits).unwrap();
        assert_eq!((t.width, t.height), (40, 20));
    }

    #[test]
    fn an_image_with_transparency_is_a_lossless_webp() {
        let img = image::RgbaImage::from_fn(30, 30, |x, _| image::Rgba([1, 2, 3, x as u8]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        let t = make(out.into_inner(), 128, &ThumbnailLimits::default()).unwrap();
        assert_eq!(t.format, ThumbnailFormat::WebP);
        let back = image::load_from_memory(&t.bytes).unwrap().to_rgba8();
        assert_eq!(back.get_pixel(20, 0).0, [1, 2, 3, 20]);
    }
}
