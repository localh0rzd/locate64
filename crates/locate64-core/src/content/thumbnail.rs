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

pub use crate::display::THUMBNAIL_BUCKETS;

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

/// Decoded pixels of a thumbnail, for a window to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    /// Four bytes per pixel, row by row, not premultiplied.
    pub rgba: Vec<u8>,
}

/// The pixels of an image `thumbnail` or `svg_thumbnail` made (JPEG or WebP),
/// or `None` when `bytes` do not decode. Dimensions are limited to the
/// thumbnail buckets' range, as the bytes may come from a Server.
pub fn decode_rgba(bytes: &[u8]) -> Option<Pixels> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(128 << 20);
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let img = reader.decode().ok()?.into_rgba8();
    Some(Pixels {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    })
}

/// A thumbnail of the SVG in `source`, rasterized to fit `bucket` (a vector
/// is sharp at any size, so a small drawing is scaled up to the bucket).
///
/// The document is hostile input. Scripts are never run (the rasterizer has
/// no script engine) and nothing outside the document is read: `<image>`
/// references (files, URLs, and data URIs alike) resolve to nothing, and the
/// rasterizer is built without system fonts, text, raster-image decoders
/// and svgz. Data URIs are refused too, although they cost no I/O: they
/// would need the raster decoders, and a nested SVG in one is more of the
/// same untrusted input to parse, for a thumbnail that is rarely the better
/// for it. The source size is limited and the canvas never exceeds the
/// bucket, however large or small the document claims to be. The time is
/// not bounded by either: a few hundred bytes of filter can take minutes,
/// and drawing cannot be interrupted. So the tree is costed first and one
/// over `RENDER_BUDGET` is refused as `TooLarge` (see `render_cost`), but
/// that is only an estimate: a caller that must bound the time runs this in
/// a process it can kill (the Server does).
pub fn svg_thumbnail<R: Read>(
    source: R,
    bucket: u32,
    limits: &ThumbnailLimits,
) -> Result<Thumbnail, ThumbnailError> {
    use resvg::{tiny_skia, usvg};
    let mut data = Vec::new();
    source
        .take(limits.max_source_bytes.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|_| ThumbnailError::Corrupt)?;
    if data.len() as u64 > limits.max_source_bytes {
        return Err(ThumbnailError::TooLarge);
    }
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let tree = usvg::Tree::from_data(&data, &usvg::Options::default(), &resolvers)
        .map_err(|_| ThumbnailError::Corrupt)?;
    let size = tree.size();
    let (w, h) = (f64::from(size.width()), f64::from(size.height()));
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return Err(ThumbnailError::Corrupt);
    }
    // fit the longest side to the bucket; a very thin drawing keeps one pixel
    let scale = f64::from(bucket) / w.max(h);
    let width = ((w * scale).round() as u32).clamp(1, bucket);
    let height = ((h * scale).round() as u32).clamp(1, bucket);
    if render_cost(tree.root(), scale) > RENDER_BUDGET {
        return Err(ThumbnailError::TooLarge);
    }
    let mut pixmap = tiny_skia::Pixmap::new(width, height).ok_or(ThumbnailError::TooLarge)?;
    let transform = tiny_skia::Transform::from_scale(
        width as f32 / size.width(),
        height as f32 / size.height(),
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let mut rgba = Vec::with_capacity(pixmap.data().len());
    for p in pixmap.pixels() {
        let c = p.demultiply();
        rgba.extend([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    let img = image::RgbaImage::from_raw(width, height, rgba).ok_or(ThumbnailError::Corrupt)?;
    encode(DynamicImage::ImageRgba8(img))
}

/// What drawing an SVG may cost, in weighted pixel operations (see
/// `render_cost`). One unit is about the work of painting one pixel of a
/// plain shape, which a release build does roughly 500 million times a
/// second (50 thousand full-canvas rects at the 512 bucket took 27 s); a
/// blur primitive measured about nine times that per pixel. The budget is
/// two seconds of that work: a cheap early refusal, not the bound on time,
/// which is the renderer process's deadline. An ordinary drop shadow or blur
/// on a bucket-sized canvas costs a few million.
const RENDER_BUDGET: f64 = 1_000_000_000.0;

/// Nodes (shapes, groups, images; a filter image counted at every use) an
/// SVG may have after parsing.
const MAX_NODES: usize = 20_000;

/// Charged to every node, for the time that costs whatever its size.
const NODE_COST: f64 = 2_000.0;

/// An estimate of the work of drawing `root` at `scale` (canvas pixels per
/// user unit), in weighted pixel operations, or infinity past `MAX_NODES`.
/// The walk stops as soon as a limit is passed.
///
/// - Every filter primitive is charged its filter region in canvas pixels
///   times a weight: blur nine, lighting and displacement eight, turbulence
///   sixteen per octave, morphology and convolution per tap (`(2r+1)^2`,
///   `order^2`), other primitives one. A filter image (`feImage`) is walked
///   at every use, so a fan-out of references multiplies.
/// - A mask, a clip path and a group that needs a layer of its own (opacity,
///   blend mode, isolation) are charged that layer, twice.
/// - A path is charged its bounding box (with the stroke) times one plus a
///   sixteenth of its segments.
/// - A pattern is charged its tile and its contents are walked.
///
/// The regions are taken at face value (a filter region of 30 times the
/// canvas costs 900 canvases). This is a pre-filter: what it lets through
/// is still limited in time by the caller's deadline.
fn render_cost(root: &resvg::usvg::Group, scale: f64) -> f64 {
    let mut cost = Cost {
        scale,
        total: 0.0,
        nodes: 0,
    };
    cost.group(root);
    if cost.nodes > MAX_NODES {
        f64::INFINITY
    } else {
        cost.total
    }
}

struct Cost {
    scale: f64,
    total: f64,
    nodes: usize,
}

impl Cost {
    /// Whether a limit is already passed, so that the walk can stop.
    fn over(&self) -> bool {
        self.nodes > MAX_NODES || self.total > RENDER_BUDGET
    }

    /// Canvas pixels in a `width` by `height` box of user units seen through
    /// `transform`.
    fn pixels(&self, width: f32, height: f32, transform: resvg::tiny_skia::Transform) -> f64 {
        let (sx, sy) = transform.get_scale();
        f64::from(width)
            * f64::from(height)
            * f64::from(sx)
            * f64::from(sy)
            * self.scale
            * self.scale
    }

    /// Canvas pixels in a box that is already in absolute user units.
    fn absolute(&self, width: f32, height: f32) -> f64 {
        self.pixels(width, height, resvg::tiny_skia::Transform::identity())
    }

    fn node_cost(&mut self) {
        self.nodes += 1;
        self.total += NODE_COST;
    }

    fn group(&mut self, group: &resvg::usvg::Group) {
        use resvg::usvg::BlendMode;
        use resvg::usvg::filtra_types::Primitive as Kind;
        self.node_cost();
        if self.over() {
            return;
        }
        let transform = group.abs_transform();
        let scale = self.scale;
        let taps = move |r: f64| (2.0 * r * scale + 1.0).min(1e6);
        for filter in group.filters() {
            let rect = filter.rect();
            let region = self.pixels(rect.width(), rect.height(), transform);
            for node in filter.nodes() {
                let weight = match &node.primitive {
                    Kind::Turbulence(t) => 16.0 * f64::from(t.num_octaves.max(1)),
                    Kind::GaussianBlur(_) | Kind::DropShadow(_) => 9.0,
                    Kind::Morphology(m) => {
                        0.5 * taps(f64::from(m.radius_x.max(0.0)))
                            * taps(f64::from(m.radius_y.max(0.0)))
                    }
                    Kind::ConvolveMatrix(c) => 1.5 * f64::from(c.order_x) * f64::from(c.order_y),
                    Kind::DiffuseLighting(_)
                    | Kind::SpecularLighting(_)
                    | Kind::DisplacementMap(_) => 8.0,
                    _ => 1.0,
                };
                self.total += region * weight;
                if let Kind::Image(root) = &node.primitive {
                    self.group(root);
                }
                if self.over() {
                    return;
                }
            }
        }
        let layered = group.clip_path().is_some()
            || group.mask().is_some()
            || group.opacity().get() < 1.0
            || group.blend_mode() != BlendMode::Normal
            || group.isolate();
        if layered && let Some(b) = group.abs_layer_bounding_box() {
            self.total += 2.0 * self.absolute(b.width(), b.height());
        }
        if let Some(clip) = group.clip_path() {
            self.group(clip.root());
        }
        if let Some(mask) = group.mask() {
            self.group(mask.root());
        }
        for node in group.children() {
            self.node(node);
            if self.over() {
                return;
            }
        }
    }

    fn node(&mut self, node: &resvg::usvg::Node) {
        use resvg::usvg::{Node, Paint};
        match node {
            Node::Group(group) => self.group(group),
            Node::Path(path) => {
                self.node_cost();
                let b = if path.stroke().is_some() {
                    path.abs_stroke_bounding_box()
                } else {
                    path.abs_bounding_box()
                };
                let complexity = 1.0 + path.data().len() as f64 / 16.0;
                if let Some(b) = b {
                    self.total += self.absolute(b.width(), b.height()) * complexity;
                }
                let paints = [
                    path.fill().map(|f| f.paint()),
                    path.stroke().map(|s| s.paint()),
                ];
                for paint in paints.into_iter().flatten() {
                    if let Paint::Pattern(pattern) = paint {
                        let rect = pattern.rect();
                        self.total +=
                            self.pixels(rect.width(), rect.height(), path.abs_transform());
                        self.group(pattern.root());
                    }
                }
            }
            _ => self.node_cost(),
        }
    }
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
    fn a_thumbnail_decodes_back_to_pixels_of_its_size() {
        let made = make(png(300, 100), 128, &ThumbnailLimits::default()).unwrap();
        let pixels = decode_rgba(&made.bytes).unwrap();
        assert_eq!((pixels.width, pixels.height), (made.width, made.height));
        assert_eq!(pixels.rgba.len(), (made.width * made.height * 4) as usize);
        assert_eq!(decode_rgba(b"not an image"), None);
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

    fn svg(bytes: &str, bucket: u32) -> Result<Thumbnail, ThumbnailError> {
        svg_thumbnail(
            Cursor::new(bytes.as_bytes().to_vec()),
            bucket,
            &ThumbnailLimits::default(),
        )
    }

    const BLUE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="100">
        <rect width="400" height="100" fill="#0000ff"/></svg>"##;

    #[test]
    fn an_svg_is_rasterized_to_fit_the_bucket() {
        let t = svg(BLUE, 128).unwrap();
        assert_eq!((t.width, t.height), (128, 32));
        let back = image::load_from_memory(&t.bytes).unwrap().to_rgba8();
        assert_eq!(back.get_pixel(60, 10).0, [0, 0, 255, 255]);
        // a vector is sharp at any size, so a small one fills the bucket
        let small = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"##;
        let t = svg(small, 256).unwrap();
        assert_eq!((t.width, t.height), (256, 256));
    }

    #[test]
    fn pathological_svg_sizes_stay_within_the_bucket() {
        for (w, h) in [
            ("1e9", "1"),
            ("1", "1e9"),
            ("0.0001", "0.0001"),
            ("1e30", "1e30"),
        ] {
            let doc = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><rect width="5" height="5"/></svg>"##
            );
            let drawn = svg(&doc, 128);
            if (w, h) == ("1e9", "1") {
                assert!(drawn.is_ok(), "{w}x{h}");
            }
            if let Ok(t) = drawn {
                assert!(t.width >= 1 && t.height >= 1, "{w}x{h}");
                assert!(t.width <= 128 && t.height <= 128, "{w}x{h}");
            }
        }
    }

    #[test]
    fn a_filter_bomb_is_refused_without_being_drawn_and_an_ordinary_blur_is_not() {
        let bomb = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <filter id="f" x="-15" y="-15" width="30" height="30">
              <feTurbulence baseFrequency="0.05" numOctaves="10"/>
              <feGaussianBlur stdDeviation="50"/></filter>
            <rect width="100" height="100" filter="url(#f)"/></svg>"##;
        let started = std::time::Instant::now();
        assert_eq!(svg(bomb, 512).unwrap_err(), ThumbnailError::TooLarge);
        assert!(started.elapsed() < std::time::Duration::from_millis(500));
        let ordinary = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <filter id="f"><feGaussianBlur stdDeviation="3"/></filter>
            <rect width="80" height="80" filter="url(#f)"/></svg>"##;
        assert!(svg(ordinary, 512).is_ok());
        // many small bombs add up
        let many = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <filter id="f" x="-3" y="-3" width="7" height="7"><feGaussianBlur stdDeviation="9"/></filter>{}</svg>"##,
            r##"<rect width="100" height="100" filter="url(#f)"/>"##.repeat(400)
        );
        assert_eq!(svg(&many, 512).unwrap_err(), ThumbnailError::TooLarge);
    }

    fn bomb_doc(defs: &str, body: &str) -> String {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">{defs}{body}</svg>"##
        )
    }

    #[test]
    fn the_measured_slow_documents_are_refused_by_the_estimate() {
        let started = std::time::Instant::now();
        let rect =
            |filter: &str| format!(r##"<rect width="100" height="100" filter="url(#{filter})"/>"##);
        // feMorphology radius 200: 35 s for one rect at bucket 512
        let morphology = bomb_doc(
            r##"<filter id="f"><feMorphology operator="dilate" radius="200"/></filter>"##,
            &rect("f"),
        );
        // feConvolveMatrix of order 30 over many rects
        let kernel = vec!["1"; 900].join(" ");
        let convolve = bomb_doc(
            &format!(
                r##"<filter id="f"><feConvolveMatrix order="30" kernelMatrix="{kernel}"/></filter>"##
            ),
            &rect("f").repeat(20),
        );
        // feImage references that fan out: 6 per level, 5 levels
        let mut defs = String::from(r##"<rect id="l0" width="100" height="100"/>"##);
        for level in 1..=5 {
            let images = format!(r##"<feImage href="#l{}"/>"##, level - 1).repeat(6);
            defs += &format!(
                r##"<filter id="f{level}">{images}</filter>
                    <g id="l{level}" filter="url(#f{level})"><rect width="100" height="100"/></g>"##
            );
        }
        let fan_out = bomb_doc(&defs, r##"<use href="#l5"/>"##);
        // one path with a very long stroked outline
        let mut d = String::from("M0 0");
        for i in 0..80_000 {
            d += &format!(" L{} {}", (i * 37) % 100, (i * 91) % 100);
        }
        let long_path = bomb_doc(
            "",
            &format!(r##"<path d="{d}" fill="none" stroke="black" stroke-width="20"/>"##),
        );
        // many layers: opacity groups over the whole canvas
        let layers = bomb_doc(
            "",
            &r##"<g opacity="0.5"><rect width="100" height="100"/></g>"##.repeat(5_000),
        );
        // many blurs
        let blurs = bomb_doc(
            r##"<filter id="f" x="-1" y="-1" width="3" height="3"><feGaussianBlur stdDeviation="9"/></filter>"##,
            &rect("f").repeat(450),
        );
        for (name, doc) in [
            ("morphology", morphology),
            ("convolve", convolve),
            ("fan-out", fan_out),
            ("long path", long_path),
            ("layers", layers),
            ("blurs", blurs),
        ] {
            assert_eq!(
                svg(&doc, 512).unwrap_err(),
                ThumbnailError::TooLarge,
                "{name}"
            );
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn an_svg_over_the_byte_limit_or_not_svg_is_refused() {
        let limits = ThumbnailLimits {
            max_source_bytes: 10,
            ..ThumbnailLimits::default()
        };
        assert_eq!(
            svg_thumbnail(Cursor::new(BLUE.as_bytes().to_vec()), 128, &limits).unwrap_err(),
            ThumbnailError::TooLarge
        );
        assert_eq!(
            svg("plain words", 128).unwrap_err(),
            ThumbnailError::Corrupt
        );
    }

    #[test]
    fn an_svg_neither_runs_scripts_nor_loads_external_references() {
        let dir = tempfile::tempdir().unwrap();
        let red = dir.path().join("red.svg");
        std::fs::write(
            &red,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50">
                <rect width="50" height="50" fill="#ff0000"/></svg>"##,
        )
        .unwrap();
        let doc = |href: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
                    width="50" height="50" onload="alert(1)">
                  <script>document.body.innerHTML = "boom"</script>
                  <image width="50" height="50" xlink:href="{href}"/>
                  <image width="50" height="50" href="http://127.0.0.1:1/x.svg"/>
                  <rect width="10" height="10" fill="#0000ff"/>
                </svg>"##
            )
        };
        let has_red = |t: &Thumbnail| {
            image::load_from_memory(&t.bytes)
                .unwrap()
                .to_rgba8()
                .pixels()
                .any(|p| p.0[0] > 200 && p.0[3] > 0)
        };
        let plain = red.display().to_string();
        // control: a rasterizer with its default resolver does load the file
        let tree = resvg::usvg::Tree::from_str(
            &doc(&plain),
            &resvg::usvg::Options::default(),
            &resvg::usvg::Resolvers::default(),
        )
        .unwrap();
        let mut pixmap = resvg::tiny_skia::Pixmap::new(50, 50).unwrap();
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::identity(),
            &mut pixmap.as_mut(),
        );
        assert!(
            pixmap.pixels().iter().any(|p| p.red() > 200),
            "the control must load the external file"
        );
        for target in [format!("file://{plain}"), plain] {
            let t = svg(&doc(&target), 50).unwrap();
            assert!(!has_red(&t), "{target} was loaded");
        }
    }
}
