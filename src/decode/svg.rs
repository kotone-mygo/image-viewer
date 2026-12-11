//! SVG (`resvg` / `usvg` 0.51): static-subset rasterisation on demand
//! (v1.1 spec §3.4, §4.2, §4.7; research `docs/research/svg.md`).
//!
//! `open` parses once and reports the intrinsic size; `frame` rasterises at the
//! requested long-edge target (or the intrinsic size without a target), clamped
//! to the per-render caps. There are no vector tiles: one raster per request.
//!
//! `.svgz` is inflated by the bounded decoder at the bottom of this file:
//! `usvg::decompress_svgz` is an unbounded `read_to_end` (research §6.3) and
//! `flate2` is not a direct dependency, so the 64 MiB decompressed cap needs
//! its own streaming decoder.

use std::io::Read;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::LazyLock;

use resvg::tiny_skia;
use resvg::usvg;

use crate::core::{
    Capabilities, Format, Frame, ImageSource, Orientation, RenderRequest, Size, SourceMeta,
    ViewerError,
};

use super::metadata::SourceMetadata;
use super::{corrupt, io_error, meta};

/// `.svg` file cap (research §6.3, spec §4.7).
const SVG_MAX_FILE: u64 = 16 << 20;
/// `.svgz` gzip cap (compressed bytes).
const SVGZ_MAX_GZIP: u64 = 4 << 20;
/// `.svgz` cap on the decompressed bytes.
const SVGZ_MAX_PLAIN: u64 = 64 << 20;
/// Per-render edge cap (spec §3.4).
const SVG_MAX_SIDE: u32 = 16_384;
/// Per-render pixel cap: 64 MP, 256 MB of RGBA (spec §3.4).
const SVG_MAX_PIXELS: u64 = 64 << 20;

/// Embedded Traditional Chinese subset (OFL), also used by the UI (spec §2.3).
const NOTO_SANS_TC_SUBSET: &[u8] = include_bytes!("../../assets/fonts/NotoSansTC-subset.ttf");

/// Font database shared by every SVG in the process. `FontdbResolver` is
/// lazy, so files without text never pay the system-font scan (research §4.4).
static FONTS: LazyLock<usvg::FontdbResolver> = LazyLock::new(|| {
    usvg::FontdbResolver::new(|| {
        let mut database = usvg::fontdb::Database::new();
        // Embedded first so per-character fallback prefers it, then system
        // fonts for the characters the subset lacks (research §4.3).
        database.load_font_data(NOTO_SANS_TC_SUBSET.to_vec());
        database.load_system_fonts();
        database
    })
});

/// Parse an SVG/SVGZ and report its intrinsic size (spec §3.2).
pub fn open(path: &Path, _metadata: SourceMetadata) -> Result<Box<dyn ImageSource>, ViewerError> {
    let text = load_svg_text(path)?;
    let tree = parse(&text)?;

    let size = tree.size();
    let (width, height) = (size.width(), size.height());
    // `usvg` rejects non-positive numeric sizes itself, but a zero-sized tree
    // would still be corrupt (spec §3.6).
    if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
        return Err(corrupt("SVG has an invalid size"));
    }

    let meta = meta(
        Format::Svg,
        Size::new(intrinsic_px(width), intrinsic_px(height)),
        Orientation::Normal,
        None,
        1,
        Vec::new(),
        Capabilities {
            scalable_render: true,
            animation: false,
            multi_page: false,
            editable: false,
        },
    );

    Ok(Box::new(SvgSource {
        meta,
        tree,
        width,
        height,
    }))
}

pub struct SvgSource {
    meta: SourceMeta,
    tree: usvg::Tree,
    /// Unrounded `usvg` size in CSS px; the render scale is derived from it.
    width: f32,
    height: f32,
}

impl ImageSource for SvgSource {
    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn frame(&mut self, index: u32, req: &RenderRequest) -> Result<Frame, ViewerError> {
        if index != 0 {
            // Page indices come from the engine, which validates them against
            // `frame_count` (spec §3.6: out-of-range page is `Internal`).
            return Err(ViewerError::internal(format!("SVG has no frame {index}")));
        }

        // `max_dimension` is a long-edge target in pixels and may upscale
        // (research §3.3); `None` means Actual Size (scale 1.0, 1 SVG px =
        // 1 device px). `DecodeQuality` is ignored: Fast renders the same
        // pixels, there is no reduced decode for vectors (research §9.2).
        let requested = match req.max_dimension {
            Some(max) => f64::from(max.max(1)) / f64::from(self.width.max(self.height)),
            None => 1.0,
        };
        let (width, height, scale) = render_size(self.width, self.height, requested);

        let mut pixmap = tiny_skia::Pixmap::new(width, height)
            .ok_or_else(|| ViewerError::internal("SVG render size is not allocatable"))?;
        let transform = tiny_skia::Transform::from_scale(scale as f32, scale as f32);
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            resvg::render(&self.tree, transform, &mut pixmap.as_mut());
        }));
        if let Err(payload) = outcome {
            return Err(panic_error("SVG renderer", payload));
        }

        Ok(super::frame(
            width,
            height,
            pixmap.take_demultiplied(),
            Orientation::Normal,
            None,
            None,
        ))
    }
}

/// usvg options fixed by the spec (research §9.3).
fn options() -> usvg::Options {
    usvg::Options {
        dpi: 96.0,
        font_family: "Noto Sans TC".to_owned(),
        languages: vec!["zh-TW".to_owned(), "en".to_owned()],
        ..usvg::Options::default()
    }
}

/// Resolvers that keep `data:` images but never read a file or URL
/// (research §6.1). Without this, `<image href="...">` reads local files.
fn resolvers() -> usvg::Resolvers<'static> {
    usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_: &str, _: &usvg::Options, _: &usvg::Resolvers| None),
        },
        font: &*FONTS,
    }
}

fn parse(text: &str) -> Result<usvg::Tree, ViewerError> {
    let options = options();
    let resolvers = resolvers();
    let parsed = catch_unwind(AssertUnwindSafe(|| {
        usvg::Tree::from_str(text, &options, &resolvers)
    }));
    match parsed {
        Ok(Ok(tree)) => Ok(tree),
        Ok(Err(error)) => Err(map_parse_error(error)),
        Err(payload) => Err(panic_error("SVG parser", payload)),
    }
}

/// `usvg::Error` → `ViewerError` (spec §3.6, research §8).
fn map_parse_error(error: usvg::Error) -> ViewerError {
    match error {
        // The 1,000,000-element limit and `max_depth` both surface as
        // `ParsingFailed(NodesLimitReached)`; `ElementsLimitReached` is never
        // constructed in 0.51 but is mapped for safety (research §8).
        usvg::Error::ParsingFailed(usvg::roxmltree::Error::NodesLimitReached)
        | usvg::Error::ElementsLimitReached => ViewerError::ResourceLimit {
            limit: "svg elements",
            actual: 1_000_000,
        },
        usvg::Error::NotAnUtf8Str => corrupt("SVG is not UTF-8"),
        usvg::Error::MalformedGZip => corrupt("malformed svgz gzip stream"),
        usvg::Error::InvalidSize => corrupt("SVG has an invalid size"),
        usvg::Error::ParsingFailed(error) => corrupt(error),
        usvg::Error::SvgzFeatureNotEnabled => {
            ViewerError::internal("SVG decoder was built without the svgz feature")
        }
    }
}

/// Panic payloads are log-only detail (spec §3.6); the banner stays generic.
fn panic_error(context: &str, payload: Box<dyn std::any::Any + Send>) -> ViewerError {
    let detail = payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    tracing::error!("{context} panicked: {detail}");
    ViewerError::internal(format!("{context} panicked"))
}

/// Intrinsic size in whole CSS px; every edge is at least 1 (spec §3.2).
fn intrinsic_px(value: f32) -> u32 {
    (value.ceil() as u32).max(1)
}

/// Pixel dimensions and the uniform transform scale for one render, clamped
/// to the 16,384 px / 64 MP caps (spec §3.4). Clamping never errors.
fn render_size(width: f32, height: f32, requested: f64) -> (u32, u32, f64) {
    let width = f64::from(width);
    let height = f64::from(height);
    let scale = if requested.is_finite() && requested > 0.0 {
        requested
    } else {
        1.0
    };

    let pixels_w = (width * scale).ceil().max(1.0);
    let pixels_h = (height * scale).ceil().max(1.0);
    let fits = pixels_w <= f64::from(SVG_MAX_SIDE)
        && pixels_h <= f64::from(SVG_MAX_SIDE)
        && pixels_w * pixels_h <= SVG_MAX_PIXELS as f64;
    if fits {
        return (pixels_w as u32, pixels_h as u32, scale);
    }

    // Long edge first: the side cap, then the largest long edge whose paired
    // short edge still fits the area cap. `floor` keeps the product under the
    // cap even though the short edge is rounded.
    let (long, short) = if width >= height {
        (width, height)
    } else {
        (height, width)
    };
    let area_long = (SVG_MAX_PIXELS as f64 * long / short)
        .sqrt()
        .floor()
        .max(1.0);
    let long_px = (long * scale)
        .ceil()
        .min(f64::from(SVG_MAX_SIDE))
        .min(area_long)
        .max(1.0);
    let area_short = (SVG_MAX_PIXELS as f64 / long_px).floor().max(1.0);
    let short_px = (short * scale)
        .ceil()
        .min(f64::from(SVG_MAX_SIDE))
        .min(area_short)
        .max(1.0);

    // Favour a sub-pixel margin over a sub-pixel crop.
    let clamped = (long_px / long).min(short_px / short);
    if width >= height {
        (long_px as u32, short_px as u32, clamped)
    } else {
        (short_px as u32, long_px as u32, clamped)
    }
}

/// Read the file with its size cap, then inflate `.svgz` with the plain cap.
fn load_svg_text(path: &Path) -> Result<String, ViewerError> {
    let bytes = read_svg_file(path)?;
    let plain = if bytes.starts_with(&[0x1f, 0x8b]) {
        decompress_svgz(&bytes)?
    } else {
        bytes
    };
    String::from_utf8(plain).map_err(|_| corrupt("SVG is not UTF-8"))
}

fn read_svg_file(path: &Path) -> Result<Vec<u8>, ViewerError> {
    let mut file = std::fs::File::open(path).map_err(|error| io_error(path, &error))?;

    // Two bytes decide whether the gzip caps or the plain caps apply.
    let mut head = [0u8; 2];
    let mut got = 0;
    while got < head.len() {
        let read = file
            .read(&mut head[got..])
            .map_err(|error| io_error(path, &error))?;
        if read == 0 {
            break;
        }
        got += read;
    }

    let gzip = got == head.len() && head == [0x1f, 0x8b];
    let (limit, label) = if gzip {
        (SVGZ_MAX_GZIP, "svgz bytes")
    } else {
        (SVG_MAX_FILE, "svg bytes")
    };

    let mut data = Vec::new();
    data.extend_from_slice(&head[..got]);
    file.take(limit + 1 - got as u64)
        .read_to_end(&mut data)
        .map_err(|error| io_error(path, &error))?;
    if data.len() as u64 > limit {
        let actual = std::fs::metadata(path)
            .map(|metadata| metadata.len())
            .unwrap_or(data.len() as u64);
        return Err(ViewerError::ResourceLimit {
            limit: label,
            actual,
        });
    }
    Ok(data)
}

fn decompress_svgz(bytes: &[u8]) -> Result<Vec<u8>, ViewerError> {
    gzip::decompress(bytes, SVGZ_MAX_PLAIN as usize).map_err(|error| match error {
        // The decoder stops at the cap, so the real size is only known to be
        // at least cap + 1.
        gzip::Error::TooLarge => ViewerError::ResourceLimit {
            limit: "svgz decoded bytes",
            actual: SVGZ_MAX_PLAIN + 1,
        },
        gzip::Error::Malformed => corrupt("malformed svgz gzip stream"),
    })
}

/// Bounded gzip/RFC 1951 decoder used for `.svgz`.
///
/// Handles gzip headers (including FEXTRA/FNAME/FCOMMENT/FHCRC) and deflate
/// stored, fixed-Huffman and dynamic-Huffman blocks. The gzip trailer is not
/// verified; its ISIZE is only an early "over the cap" hint, and the streaming
/// output cap is what actually bounds memory (research §6.3).
mod gzip {
    #[derive(Debug)]
    pub(super) enum Error {
        Malformed,
        TooLarge,
    }

    const MAX_BITS: usize = 15;

    const LENGTH_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LENGTH_EXTRA: [u32; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DISTANCE_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DISTANCE_EXTRA: [u32; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];
    /// Order in which the code-length code lengths are stored.
    const CODE_LENGTH_ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    const FIXED_LITERAL_LENGTHS: [u8; 288] = fixed_literal_lengths();
    const FIXED_DISTANCE_LENGTHS: [u8; 32] = [5; 32];

    const fn fixed_literal_lengths() -> [u8; 288] {
        let mut lengths = [0u8; 288];
        let mut index = 0;
        while index < 144 {
            lengths[index] = 8;
            index += 1;
        }
        while index < 256 {
            lengths[index] = 9;
            index += 1;
        }
        while index < 280 {
            lengths[index] = 7;
            index += 1;
        }
        while index < 288 {
            lengths[index] = 8;
            index += 1;
        }
        lengths
    }

    pub(super) fn decompress(data: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
        let body = deflate_body(data)?;
        if let Some(size) = gzip_isize(data) {
            // ISIZE is the real size modulo 2^32, so a value over the cap can
            // only belong to a stream that is over the cap. Streaming still
            // protects when the value is forged.
            if size > u64::try_from(limit).unwrap_or(u64::MAX) {
                return Err(Error::TooLarge);
            }
        }

        let fixed_literal = Huffman::new(&FIXED_LITERAL_LENGTHS)?;
        let fixed_distance = Huffman::new(&FIXED_DISTANCE_LENGTHS)?;
        let mut out = Vec::with_capacity(body.len().saturating_mul(4).min(limit).min(1 << 20));
        let mut bits = Bits::new(body);
        loop {
            let last = bits.bits(1)? == 1;
            match bits.bits(2)? {
                0 => stored(&mut bits, &mut out, limit)?,
                1 => huffman_block(&mut bits, &fixed_literal, &fixed_distance, &mut out, limit)?,
                2 => dynamic_block(&mut bits, &mut out, limit)?,
                _ => return Err(Error::Malformed),
            }
            if last {
                return Ok(out);
            }
        }
    }

    fn stored(bits: &mut Bits<'_>, out: &mut Vec<u8>, limit: usize) -> Result<(), Error> {
        bits.align();
        let length = bits.u16_le()?;
        let complement = bits.u16_le()?;
        if length != !complement {
            return Err(Error::Malformed);
        }
        for _ in 0..length {
            let byte = bits.byte()?;
            if out.len() >= limit {
                return Err(Error::TooLarge);
            }
            out.push(byte);
        }
        Ok(())
    }

    fn huffman_block(
        bits: &mut Bits<'_>,
        literal: &Huffman,
        distance: &Huffman,
        out: &mut Vec<u8>,
        limit: usize,
    ) -> Result<(), Error> {
        loop {
            let symbol = literal.decode(bits)?;
            match symbol {
                0..=255 => {
                    if out.len() >= limit {
                        return Err(Error::TooLarge);
                    }
                    out.push(symbol as u8);
                }
                256 => return Ok(()),
                _ => {
                    let length_index = usize::from(symbol - 257);
                    let base = *LENGTH_BASE.get(length_index).ok_or(Error::Malformed)?;
                    let extra = LENGTH_EXTRA[length_index];
                    let length = usize::from(base) + bits.bits(extra)? as usize;

                    let distance_index = usize::from(distance.decode(bits)?);
                    let base = *DISTANCE_BASE.get(distance_index).ok_or(Error::Malformed)?;
                    let extra = DISTANCE_EXTRA[distance_index];
                    let distance = usize::from(base) + bits.bits(extra)? as usize;
                    if distance > out.len() {
                        return Err(Error::Malformed);
                    }
                    if out.len() + length > limit {
                        return Err(Error::TooLarge);
                    }
                    let start = out.len() - distance;
                    for offset in 0..length {
                        let byte = out[start + offset];
                        out.push(byte);
                    }
                }
            }
        }
    }

    fn dynamic_block(bits: &mut Bits<'_>, out: &mut Vec<u8>, limit: usize) -> Result<(), Error> {
        let literal_count = bits.bits(5)? as usize + 257;
        let distance_count = bits.bits(5)? as usize + 1;
        let code_count = bits.bits(4)? as usize + 4;

        let mut code_lengths = [0u8; 19];
        for &slot in CODE_LENGTH_ORDER.iter().take(code_count) {
            code_lengths[slot] = bits.bits(3)? as u8;
        }
        let code_length_table = Huffman::new(&code_lengths)?;

        let total = literal_count + distance_count;
        let mut lengths = Vec::with_capacity(total);
        while lengths.len() < total {
            let symbol = code_length_table.decode(bits)?;
            match symbol {
                0..=15 => lengths.push(symbol as u8),
                16 => {
                    let previous = *lengths.last().ok_or(Error::Malformed)?;
                    let repeat = 3 + bits.bits(2)? as usize;
                    lengths.extend(std::iter::repeat_n(previous, repeat));
                }
                17 => {
                    let repeat = 3 + bits.bits(3)? as usize;
                    lengths.extend(std::iter::repeat_n(0, repeat));
                }
                18 => {
                    let repeat = 11 + bits.bits(7)? as usize;
                    lengths.extend(std::iter::repeat_n(0, repeat));
                }
                _ => return Err(Error::Malformed),
            }
            if lengths.len() > total {
                return Err(Error::Malformed);
            }
        }

        let literal = Huffman::new(&lengths[..literal_count])?;
        let distance = Huffman::new(&lengths[literal_count..])?;
        huffman_block(bits, &literal, &distance, out, limit)
    }

    /// Skips a gzip member header and returns the deflate stream.
    fn deflate_body(data: &[u8]) -> Result<&[u8], Error> {
        if data.len() < 18 || data[0] != 0x1f || data[1] != 0x8b || data[2] != 8 {
            return Err(Error::Malformed);
        }
        let flags = data[3];
        let mut offset = 10;
        if flags & 0x04 != 0 {
            let extra = u16_at(data, offset)?;
            offset += 2 + extra;
            if offset > data.len() {
                return Err(Error::Malformed);
            }
        }
        if flags & 0x08 != 0 {
            offset = zero_terminated(data, offset)?;
        }
        if flags & 0x10 != 0 {
            offset = zero_terminated(data, offset)?;
        }
        if flags & 0x02 != 0 {
            offset = offset.checked_add(2).ok_or(Error::Malformed)?;
            if offset > data.len() {
                return Err(Error::Malformed);
            }
        }
        // A trailer must still be present after at least one deflate byte.
        if offset + 1 > data.len().saturating_sub(8) {
            return Err(Error::Malformed);
        }
        Ok(&data[offset..])
    }

    fn u16_at(data: &[u8], offset: usize) -> Result<usize, Error> {
        let bytes = data.get(offset..offset + 2).ok_or(Error::Malformed)?;
        Ok(usize::from(u16::from_le_bytes([bytes[0], bytes[1]])))
    }

    fn zero_terminated(data: &[u8], mut offset: usize) -> Result<usize, Error> {
        while *data.get(offset).ok_or(Error::Malformed)? != 0 {
            offset += 1;
        }
        Ok(offset + 1)
    }

    fn gzip_isize(data: &[u8]) -> Option<u64> {
        let trailer = data.get(data.len().checked_sub(4)?..)?;
        Some(u64::from(u32::from_le_bytes([
            trailer[0], trailer[1], trailer[2], trailer[3],
        ])))
    }

    /// Canonical Huffman table (RFC 1951 §3.2.2).
    struct Huffman {
        counts: [u16; MAX_BITS + 1],
        first_code: [u32; MAX_BITS + 1],
        offsets: [u32; MAX_BITS + 1],
        symbols: Vec<u16>,
    }

    impl Huffman {
        fn new(lengths: &[u8]) -> Result<Self, Error> {
            let mut counts = [0u16; MAX_BITS + 1];
            for &length in lengths {
                if usize::from(length) > MAX_BITS {
                    return Err(Error::Malformed);
                }
                counts[usize::from(length)] += 1;
            }
            // A zero length means "symbol unused": those entries have no code
            // and must not consume canonical code space.
            counts[0] = 0;

            // Reject over-subscribed codes; incomplete codes decode as
            // `Malformed` if they are actually used.
            let mut left: i64 = 1;
            for count in counts.iter().skip(1) {
                left = (left << 1) - i64::from(*count);
                if left < 0 {
                    return Err(Error::Malformed);
                }
            }

            let mut first_code = [0u32; MAX_BITS + 1];
            let mut code = 0u32;
            for bits in 1..=MAX_BITS {
                code = (code + u32::from(counts[bits - 1])) << 1;
                first_code[bits] = code;
            }

            let mut offsets = [0u32; MAX_BITS + 1];
            let mut total = 0u32;
            for bits in 1..=MAX_BITS {
                offsets[bits] = total;
                total += u32::from(counts[bits]);
            }

            let mut symbols = vec![0u16; total as usize];
            let mut next = offsets;
            for (symbol, &length) in lengths.iter().enumerate() {
                let length = usize::from(length);
                if length != 0 {
                    symbols[next[length] as usize] = symbol as u16;
                    next[length] += 1;
                }
            }

            Ok(Self {
                counts,
                first_code,
                offsets,
                symbols,
            })
        }

        fn decode(&self, bits: &mut Bits<'_>) -> Result<u16, Error> {
            let mut code = 0u32;
            for length in 1..=MAX_BITS {
                code = (code << 1) | u32::from(bits.bit()?);
                let count = u32::from(self.counts[length]);
                if count != 0 {
                    let first = self.first_code[length];
                    if code >= first && code - first < count {
                        let index = self.offsets[length] + (code - first);
                        return Ok(self.symbols[index as usize]);
                    }
                }
            }
            Err(Error::Malformed)
        }
    }

    /// Deflate bit order: payload bits are least-significant first, Huffman
    /// codes most-significant first (RFC 1951 §3.1.1).
    struct Bits<'a> {
        data: &'a [u8],
        position: usize,
    }

    impl<'a> Bits<'a> {
        fn new(data: &'a [u8]) -> Self {
            Self { data, position: 0 }
        }

        fn bits(&mut self, count: u32) -> Result<u32, Error> {
            let mut value = 0;
            for index in 0..count {
                value |= u32::from(self.bit()?) << index;
            }
            Ok(value)
        }

        fn bit(&mut self) -> Result<u8, Error> {
            let byte = *self.data.get(self.position / 8).ok_or(Error::Malformed)?;
            let bit = (byte >> (self.position % 8)) & 1;
            self.position += 1;
            Ok(bit)
        }

        fn align(&mut self) {
            self.position = (self.position + 7) & !7;
        }

        fn byte(&mut self) -> Result<u8, Error> {
            let byte = *self.data.get(self.position / 8).ok_or(Error::Malformed)?;
            self.position += 8;
            Ok(byte)
        }

        fn u16_le(&mut self) -> Result<u16, Error> {
            let low = self.byte()?;
            let high = self.byte()?;
            Ok(u16::from_le_bytes([low, high]))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use tempfile::TempDir;

    use super::*;

    /// `gzip -9 -n` of `FIXTURE_SVG`; dynamic-Huffman block with FNAME absent,
    /// so the test needs no gzip encoder of its own.
    const FIXTURE_SVGZ: &[u8] = &[
        0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x03, 0x75, 0x8f, 0xcb, 0x0e, 0x82,
        0x40, 0x0c, 0x45, 0xf7, 0x7c, 0x45, 0x53, 0xf7, 0x4c, 0x05, 0x24, 0xc6, 0x30, 0x2c, 0x5c,
        0xe3, 0x0f, 0xb8, 0x23, 0xe5, 0x31, 0x93, 0xa0, 0x10, 0x98, 0x30, 0xf8, 0xf7, 0x76, 0x88,
        0x31, 0x6e, 0xec, 0xa6, 0xaf, 0x7b, 0x6e, 0xd3, 0x62, 0x59, 0x7b, 0xd8, 0x1e, 0xc3, 0x73,
        0xd1, 0x68, 0x9c, 0x9b, 0x2e, 0x4a, 0x79, 0xef, 0x63, 0x9f, 0xc6, 0xe3, 0xdc, 0xab, 0x84,
        0x88, 0x94, 0x28, 0x10, 0xbc, 0x6d, 0x9c, 0xd1, 0x78, 0x4c, 0x08, 0xc1, 0xb4, 0xb6, 0x37,
        0x4e, 0xe3, 0x59, 0xea, 0xd5, 0xb6, 0xfe, 0x3a, 0x6e, 0x1a, 0x09, 0x08, 0x64, 0x0b, 0x32,
        0x2c, 0x23, 0x80, 0x62, 0x6e, 0xd9, 0xfd, 0xa5, 0x3a, 0x3b, 0x0c, 0x1a, 0x0f, 0x69, 0x9a,
        0xe7, 0xcc, 0xa8, 0x76, 0x80, 0xed, 0xcc, 0x43, 0x0b, 0x2c, 0x5e, 0xb9, 0x48, 0xf8, 0xa5,
        0x31, 0x93, 0x3c, 0x6b, 0x4c, 0xb2, 0x2f, 0xd1, 0x75, 0xcc, 0x44, 0x1f, 0x62, 0xaa, 0x9d,
        0x81, 0x46, 0xe3, 0x2d, 0x5c, 0x85, 0x2a, 0x25, 0x90, 0xfb, 0x55, 0xbe, 0x77, 0xf7, 0x1f,
        0x24, 0x04, 0xc2, 0x38, 0xd5, 0x6c, 0x9d, 0xb8, 0x52, 0x7c, 0x0a, 0x06, 0x45, 0x78, 0xac,
        0x8c, 0xde, 0x25, 0x8e, 0xf7, 0xbd, 0x01, 0x01, 0x00, 0x00,
    ];

    const FIXTURE_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80" viewBox="0 0 120 80">
  <rect width="120" height="80" fill="#3366cc"/>
  <circle cx="60" cy="40" r="24" fill="#ffcc00"/>
  <path d="M0 80 L30 20 L60 80 Z" fill="#ffffff" opacity="0.5"/>
</svg>
"##;

    /// 1×1 opaque red PNG; a valid file the external-href test must never load.
    const RED_PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xf8,
        0xcf, 0xc0, 0xf0, 0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x56, 0xc7, 0x2f, 0x0d, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    fn write(dir: &TempDir, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).expect("temporary SVG must be writable");
        path
    }

    fn open_svg(path: &Path) -> Box<dyn ImageSource> {
        super::open(path, SourceMetadata::default()).expect("SVG must open")
    }

    fn frame_of(source: &mut dyn ImageSource, max_dimension: Option<u32>) -> Frame {
        source
            .frame(
                0,
                &RenderRequest {
                    max_dimension,
                    quality: crate::core::DecodeQuality::Full,
                },
            )
            .expect("SVG must render")
    }

    #[test]
    fn canvas_size_and_meta() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            &dir,
            "canvas.svg",
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="600" height="400"><rect width="600" height="400" fill="#123456"/></svg>"##,
        );

        let mut source = open_svg(&path);
        let meta = source.meta();
        assert_eq!(meta.format, Format::Svg);
        assert_eq!(meta.frame_count, 1);
        assert_eq!(meta.page, 0);
        assert_eq!(meta.size, Size::new(600, 400));
        assert_eq!(meta.orientation, Orientation::Normal);
        assert!(meta.delays.is_empty());
        assert!(meta.icc_profile.is_none());
        assert!(meta.capabilities.scalable_render);
        assert!(!meta.capabilities.multi_page);
        assert!(!meta.capabilities.animation);
        assert!(!meta.capabilities.editable);

        let frame = frame_of(&mut *source, None);
        assert_eq!(frame.size(), Size::new(600, 400));
        assert_eq!(frame.rgba8.len(), 600 * 400 * 4);
        assert_eq!(&frame.rgba8[..4], &[0x12, 0x34, 0x56, 0xff]);
    }

    #[test]
    fn viewbox_and_declared_size_rules() {
        let dir = tempfile::tempdir().unwrap();
        let head = r##"<svg xmlns="http://www.w3.org/2000/svg""##;

        // Only a viewBox: the size is the viewBox size.
        let viewbox = write(
            &dir,
            "viewbox.svg",
            format!(r##"{head} viewBox="0 0 300 200"><rect width="300" height="200"/></svg>"##)
                .as_bytes(),
        );
        assert_eq!(open_svg(&viewbox).meta().size, Size::new(300, 200));

        // width/height win; the viewBox aspect is folded into usvg's root
        // transform instead of changing the canvas.
        let stretch = write(
            &dir,
            "stretch.svg",
            format!(
                r##"{head} viewBox="0 0 300 200" width="600" height="200"><rect width="300" height="200"/></svg>"##
            )
            .as_bytes(),
        );
        assert_eq!(open_svg(&stretch).meta().size, Size::new(600, 200));

        // A single declared edge is derived from the viewBox aspect.
        let partial = write(
            &dir,
            "partial.svg",
            format!(
                r##"{head} viewBox="0 0 600 400" width="300"><rect width="600" height="400"/></svg>"##
            )
            .as_bytes(),
        );
        assert_eq!(open_svg(&partial).meta().size, Size::new(300, 200));

        // No width/height/viewBox: the content bounding box is the size.
        let bbox = write(
            &dir,
            "bbox.svg",
            format!(r##"{head}><rect x="10" y="20" width="120" height="80"/></svg>"##).as_bytes(),
        );
        assert_eq!(open_svg(&bbox).meta().size, Size::new(130, 100));

        // Square canvas stays square.
        let square = write(
            &dir,
            "square.svg",
            format!(r##"{head} width="64" height="64"><rect width="64" height="64"/></svg>"##)
                .as_bytes(),
        );
        assert_eq!(open_svg(&square).meta().size, Size::new(64, 64));

        // Physical units use the 96 dpi document DPI and round up to whole px.
        let mm = write(
            &dir,
            "mm.svg",
            format!(
                r##"{head} width="210mm" height="297mm"><rect width="210mm" height="297mm"/></svg>"##
            )
            .as_bytes(),
        );
        assert_eq!(open_svg(&mm).meta().size, Size::new(794, 1123));
    }

    #[test]
    fn max_dimension_preserves_aspect() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            &dir,
            "aspect.svg",
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="200"><rect width="400" height="200" fill="#ffffff"/></svg>"##,
        );
        let mut source = open_svg(&path);
        assert_eq!(frame_of(&mut *source, Some(100)).size(), Size::new(100, 50));
        assert_eq!(
            frame_of(&mut *source, Some(800)).size(),
            Size::new(800, 400)
        );
        assert_eq!(frame_of(&mut *source, Some(123)).size(), Size::new(123, 62));
        assert_eq!(frame_of(&mut *source, Some(1)).size(), Size::new(1, 1));
    }

    #[test]
    fn actual_size_is_intrinsic_pixels() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            &dir,
            "actual.svg",
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="37" height="23"><rect width="10" height="10" fill="#ff0000"/></svg>"##,
        );
        let mut source = open_svg(&path);
        let frame = frame_of(&mut *source, None);
        assert_eq!(frame.size(), Size::new(37, 23));
        assert_eq!(frame.rgba8.len(), 37 * 23 * 4);
        // 1 SVG px = 1 device px: the 10×10 rect fills the top-left corner.
        assert_eq!(&frame.rgba8[..4], &[255, 0, 0, 255]);
        let corner = (37 * 23 - 1) * 4;
        assert_eq!(frame.rgba8[corner + 3], 0);
    }

    #[test]
    fn bad_xml_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let broken = write(&dir, "broken.svg", b"<svg><rect></svg>");
        assert!(matches!(
            super::open(&broken, SourceMetadata::default()),
            Err(ViewerError::Corrupt { .. })
        ));

        let binary = write(&dir, "binary.svg", &[0xff, 0xfe, 0x00, 0x41]);
        assert!(matches!(
            super::open(&binary, SourceMetadata::default()),
            Err(ViewerError::Corrupt { .. })
        ));

        let empty = write(&dir, "empty.svg", b"");
        assert!(matches!(
            super::open(&empty, SourceMetadata::default()),
            Err(ViewerError::Corrupt { .. })
        ));

        // `usvg::Error::InvalidSize` (zero/negative declared size) is corrupt.
        let zero = write(
            &dir,
            "zero.svg",
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="0" height="10"/>"##,
        );
        assert!(matches!(
            super::open(&zero, SourceMetadata::default()),
            Err(ViewerError::Corrupt { .. })
        ));
    }

    #[test]
    fn external_image_href_is_never_read() {
        let dir = tempfile::tempdir().unwrap();
        let secret = write(&dir, "secret.png", RED_PNG);
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image href="{}" width="10" height="10"/><image href="file:///etc/passwd" width="10" height="10"/></svg>"##,
            secret.display()
        );
        let path = write(&dir, "href.svg", svg.as_bytes());

        // Opening must not fail and must not read the file: the only way the
        // sentinel PNG could show up is through the default file resolver.
        let mut source =
            super::open(&path, SourceMetadata::default()).expect("external href is skipped");
        let frame = frame_of(&mut *source, None);
        assert_eq!(frame.size(), Size::new(10, 10));
        assert!(
            frame
                .rgba8
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[3] == 0),
            "external image data leaked into the frame"
        );
    }

    #[test]
    fn oversized_target_is_clamped_not_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            &dir,
            "wide.svg",
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="2000000" height="1"><rect width="2000000" height="1" fill="#00ff00"/></svg>"##,
        );
        let mut source = open_svg(&path);
        assert_eq!(source.meta().size, Size::new(2_000_000, 1));

        // The requested target is 100,000,000 × 50 pixels; the side cap wins.
        let frame = frame_of(&mut *source, Some(100_000_000));
        assert_eq!(frame.size(), Size::new(16_384, 50));
        assert!(u64::from(frame.width) * u64::from(frame.height) <= SVG_MAX_PIXELS);
        assert_eq!(frame.rgba8.len(), 16_384 * 50 * 4);
    }

    #[test]
    fn render_size_never_exceeds_caps() {
        let (width, height, scale) = render_size(6000.0, 4000.0, 1e9);
        assert!(width <= SVG_MAX_SIDE && height <= SVG_MAX_SIDE);
        assert!(u64::from(width) * u64::from(height) <= SVG_MAX_PIXELS);
        let aspect = f64::from(width) / f64::from(height);
        assert!((aspect - 1.5).abs() < 0.01, "aspect {aspect}");
        assert!((f64::from(width) - 6000.0 * scale).abs() <= 1.0);

        // A square source hits the area cap before the side cap.
        let (width, height, _) = render_size(100.0, 100.0, 1e6);
        assert_eq!(width, height);
        assert!(u64::from(width) * u64::from(height) <= SVG_MAX_PIXELS);
    }

    #[test]
    fn svgz_round_trip_matches_plain_svg() {
        let dir = tempfile::tempdir().unwrap();
        let plain = write(&dir, "plain.svg", FIXTURE_SVG.as_bytes());
        let packed = write(&dir, "packed.svgz", FIXTURE_SVGZ);

        // The bounded decoder must reproduce the fixture byte for byte.
        assert_eq!(
            gzip::decompress(FIXTURE_SVGZ, SVGZ_MAX_PLAIN as usize).unwrap(),
            FIXTURE_SVG.as_bytes()
        );

        let mut plain_source = open_svg(&plain);
        let mut packed_source = open_svg(&packed);
        assert_eq!(plain_source.meta().size, Size::new(120, 80));
        assert_eq!(packed_source.meta().size, Size::new(120, 80));

        let plain_frame = frame_of(&mut *plain_source, None);
        let packed_frame = frame_of(&mut *packed_source, None);
        assert_eq!(plain_frame.size(), packed_frame.size());
        assert_eq!(
            plain_frame.rgba8, packed_frame.rgba8,
            "svgz decode differs from the plain SVG"
        );

        // The centre pixel is the yellow circle, not the blue rect.
        let centre = (40 * 120 + 60) * 4;
        assert_eq!(&packed_frame.rgba8[centre..centre + 4], &[255, 204, 0, 255]);
    }

    #[test]
    fn stored_and_fixed_blocks_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let stored_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="7"><rect width="9" height="7" fill="#ff0000"/></svg>"##;
        let stored = write(&dir, "stored.svgz", &gz_stored(stored_svg));
        let mut source = open_svg(&stored);
        assert_eq!(source.meta().size, Size::new(9, 7));
        let frame = frame_of(&mut *source, None);
        assert_eq!(frame.size(), Size::new(9, 7));
        assert_eq!(&frame.rgba8[..4], &[255, 0, 0, 255]);

        let fixed_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="11" height="5"><rect width="11" height="5" fill="#00ff00"/></svg>"##;
        let fixed = write(&dir, "fixed.svgz", &gz_fixed(fixed_svg));
        let mut source = open_svg(&fixed);
        assert_eq!(source.meta().size, Size::new(11, 5));
        let frame = frame_of(&mut *source, None);
        assert_eq!(frame.size(), Size::new(11, 5));
        assert_eq!(&frame.rgba8[..4], &[0, 255, 0, 255]);
    }

    #[test]
    fn svgz_header_flags_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="6" height="4"><rect width="6" height="4" fill="#0000ff"/></svg>"##;

        // FHCRC | FEXTRA | FNAME | FCOMMENT (flags 0x1e).
        let mut member = vec![0x1f, 0x8b, 0x08, 0x1e, 0, 0, 0, 0, 0, 0xff];
        member.extend_from_slice(&[3, 0, 1, 2, 3]); // XLEN = 3
        member.extend_from_slice(b"member.svg\0");
        member.extend_from_slice(b"comment\0");
        member.extend_from_slice(&[0, 0]); // FHCRC (not validated)
                                           // Reuse the stored-block body and trailer, dropping its plain header.
        member.extend_from_slice(&gz_stored(svg)[10..]);

        let path = write(&dir, "flags.svgz", &member);
        let mut source = open_svg(&path);
        assert_eq!(source.meta().size, Size::new(6, 4));
        let frame = frame_of(&mut *source, None);
        assert_eq!(&frame.rgba8[..4], &[0, 0, 255, 255]);
    }

    #[test]
    fn svgz_gzip_size_cap_is_a_resource_limit() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = vec![0u8; (SVGZ_MAX_GZIP + 1) as usize];
        bytes[0] = 0x1f;
        bytes[1] = 0x8b;
        let path = write(&dir, "big.svgz", &bytes);

        match super::open(&path, SourceMetadata::default()) {
            Err(ViewerError::ResourceLimit { limit, actual }) => {
                assert_eq!(limit, "svgz bytes");
                assert_eq!(actual, SVGZ_MAX_GZIP + 1);
            }
            Ok(_) => panic!("oversized svgz must be refused"),
            Err(error) => panic!("unexpected error: {error:?}"),
        }
    }

    #[test]
    fn svgz_decompressed_cap_is_a_resource_limit() {
        let dir = tempfile::tempdir().unwrap();
        // 1 + runs × 258 bytes expand past the 64 MiB cap; ISIZE is honest,
        // so the early hint refuses the file without inflating it.
        let runs = (SVGZ_MAX_PLAIN as usize / 258) + 1;
        let bomb = write(&dir, "bomb.svgz", &gzip_bomb(runs));

        match super::open(&bomb, SourceMetadata::default()) {
            Err(ViewerError::ResourceLimit { limit, .. }) => {
                assert_eq!(limit, "svgz decoded bytes");
            }
            Ok(_) => panic!("cap exceeded must be refused"),
            Err(error) => panic!("unexpected error: {error:?}"),
        }

        // Forged ISIZE = 0: the streaming cap still catches it.
        let forged = gzip_bomb_with_size(64, 0);
        assert!(matches!(
            gzip::decompress(&forged, 16 * 1024),
            Err(gzip::Error::TooLarge)
        ));
    }

    #[test]
    fn truncated_gzip_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            &dir,
            "truncated.svgz",
            &[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0, 0],
        );
        assert!(matches!(
            super::open(&path, SourceMetadata::default()),
            Err(ViewerError::Corrupt { .. })
        ));
    }

    #[test]
    fn svg_file_size_cap_is_a_resource_limit() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = vec![b' '; (SVG_MAX_FILE + 1) as usize];
        let path = write(&dir, "big.svg", &bytes);

        match super::open(&path, SourceMetadata::default()) {
            Err(ViewerError::ResourceLimit { limit, actual }) => {
                assert_eq!(limit, "svg bytes");
                assert_eq!(actual, SVG_MAX_FILE + 1);
            }
            Ok(_) => panic!("oversized svg must be refused"),
            Err(error) => panic!("unexpected error: {error:?}"),
        }
    }

    #[test]
    fn nested_depth_limit_is_a_resource_limit() {
        let dir = tempfile::tempdir().unwrap();
        let mut svg =
            String::from(r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">"##);
        for _ in 0..1500 {
            svg.push_str("<g>");
        }
        for _ in 0..1500 {
            svg.push_str("</g>");
        }
        svg.push_str("</svg>");
        let path = write(&dir, "deep.svg", svg.as_bytes());

        match super::open(&path, SourceMetadata::default()) {
            Err(ViewerError::ResourceLimit { limit, .. }) => assert_eq!(limit, "svg elements"),
            Ok(_) => panic!("depth limit must be a resource limit"),
            Err(error) => panic!("unexpected error: {error:?}"),
        }
    }

    #[test]
    fn ignored_features_are_not_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            &dir,
            "ignored.svg",
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><script>alert(1)</script><foreignObject width="8" height="8"><div xmlns="http://www.w3.org/1999/xhtml">x</div></foreignObject><a href="#x"><rect width="8" height="8" fill="#00ff00"><animate attributeName="width" to="4" dur="1s"/></rect></a></svg>"##,
        );
        let mut source = open_svg(&path);
        let frame = frame_of(&mut *source, None);
        assert_eq!(frame.size(), Size::new(8, 8));
        assert_eq!(&frame.rgba8[..4], &[0, 255, 0, 255]);
    }

    #[test]
    fn unknown_font_family_is_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            &dir,
            "font.svg",
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><text x="1" y="15" font-family="NoSuchFontFamily" font-size="14">Hello</text></svg>"##,
        );
        let mut source = open_svg(&path);
        // Fallback may or may not find a face; the contract is "no error".
        let frame = frame_of(&mut *source, None);
        assert_eq!(frame.size(), Size::new(40, 20));
    }

    #[test]
    fn embedded_font_renders_cjk_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            &dir,
            "text.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="30"><text x="2" y="22" font-family="Noto Sans TC" font-size="20" fill="#000000">中文</text></svg>"##
                .as_bytes(),
        );
        let mut source = open_svg(&path);
        let frame = frame_of(&mut *source, None);
        assert!(
            frame
                .rgba8
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[3] != 0),
            "CJK text was not rasterised; the embedded font is missing"
        );
    }

    /// Gzip wrapper with a hand-written deflate stream; the trailer is valid
    /// as well, so the streams are real gzip members.
    fn gzip_wrap(deflate: &[u8], crc: u32, size: u32) -> Vec<u8> {
        let mut out = vec![0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff];
        out.extend_from_slice(deflate);
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out
    }

    fn gz_stored(data: &[u8]) -> Vec<u8> {
        assert!(data.len() <= usize::from(u16::MAX));
        let length = data.len() as u16;
        let mut deflate = vec![0x01]; // BFINAL = 1, BTYPE = 00 (stored)
        deflate.extend_from_slice(&length.to_le_bytes());
        deflate.extend_from_slice(&(!length).to_le_bytes());
        deflate.extend_from_slice(data);
        gzip_wrap(&deflate, crc32(data), data.len() as u32)
    }

    fn gz_fixed(data: &[u8]) -> Vec<u8> {
        let mut writer = BitWriter::new();
        writer.lsb(0b011, 3); // BFINAL = 1, BTYPE = 01 (fixed Huffman)
        for &byte in data {
            let (code, bits) = fixed_literal_code(byte);
            writer.msb(code, bits);
        }
        writer.msb(0, 7); // end of block (symbol 256)
        gzip_wrap(&writer.finish(), crc32(data), data.len() as u32)
    }

    fn gzip_bomb(runs: usize) -> Vec<u8> {
        let size = (runs * 258 + 1) as u32;
        gzip_bomb_with_size(runs, size)
    }

    /// Fixed-Huffman stream of `runs` length-258/distance-1 matches after one
    /// literal zero; expands to `runs * 258 + 1` bytes from a few hundred KiB.
    fn gzip_bomb_with_size(runs: usize, size: u32) -> Vec<u8> {
        let mut writer = BitWriter::new();
        writer.lsb(0b011, 3); // BFINAL = 1, BTYPE = 01 (fixed Huffman)
        writer.msb(0b0011_0000, 8); // literal 0
        for _ in 0..runs {
            writer.msb(0b1100_0101, 8); // symbol 285: length 258, no extra bits
            writer.msb(0, 5); // distance code 0: distance 1, no extra bits
        }
        writer.msb(0, 7); // end of block
        let deflate = writer.finish();
        // CRC-32 is not verified by the bounded decoder; pass a placeholder.
        gzip_wrap(&deflate, 0, size)
    }

    fn fixed_literal_code(symbol: u8) -> (u32, u32) {
        match symbol {
            0..=143 => (0x30 + u32::from(symbol), 8),
            144..=255 => (0x190 + u32::from(symbol - 144), 9),
        }
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = 0u32.wrapping_sub(crc & 1);
                crc = (crc >> 1) ^ (0xedb8_8320 & mask);
            }
        }
        !crc
    }

    struct BitWriter {
        bytes: Vec<u8>,
        current: u8,
        used: u8,
    }

    impl BitWriter {
        fn new() -> Self {
            Self {
                bytes: Vec::new(),
                current: 0,
                used: 0,
            }
        }

        fn bit(&mut self, value: u32) {
            self.current |= ((value & 1) as u8) << self.used;
            self.used += 1;
            if self.used == 8 {
                self.bytes.push(self.current);
                self.current = 0;
                self.used = 0;
            }
        }

        /// Deflate payload bits: least-significant bit first.
        fn lsb(&mut self, value: u32, count: u32) {
            for index in 0..count {
                self.bit(value >> index);
            }
        }

        /// Huffman codes: most-significant bit first.
        fn msb(&mut self, code: u32, count: u32) {
            for index in (0..count).rev() {
                self.bit(code >> index);
            }
        }

        fn finish(mut self) -> Vec<u8> {
            if self.used > 0 {
                self.bytes.push(self.current);
            }
            self.bytes
        }
    }
}
