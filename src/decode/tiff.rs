//! TIFF: multi-page paging with per-page metadata (v1.1 §3.2, §4.2, §4.7).
//!
//! `open` walks the IFD chain once to count pages without decoding pixels;
//! `page_meta` and `frame` seek to the requested page. Pages are decoded one at
//! a time and never cached (v1.1 §3.7). The photometric checks and the RGBA
//! conversions are the v1 ones; only the page handling and error mapping are new.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use tiff::decoder::{Decoder, DecodingResult, Limits};
use tiff::tags::Tag;
use tiff::ColorType;

use crate::core::{
    Cancel, Capabilities, Format, Frame, ImageSource, Orientation, RenderRequest, Size, SourceMeta,
    ViewerError,
};

use super::metadata::SourceMetadata;
use super::{check_size, corrupt, frame, io_error};

/// v1.1 §3.5 decoded budget. The crate default (256 MiB) would reject RGB pages
/// above ~89 MP before the 375 MP gate could run (research §6.3).
const DECODED_BUDGET: usize = 1_500_000_000;

/// Defensive cap on the IFD chain walk: the crate detects cycles, but a corrupt
/// chain must never make page counting unbounded (research §2.3).
const MAX_PAGES: u32 = 65_535;

pub fn open(path: &Path, _metadata: SourceMetadata) -> Result<Box<dyn ImageSource>, ViewerError> {
    let mut decoder = open_decoder(path)?;
    let page_count = count_pages(&mut decoder, path)?;
    // `count_pages` leaves the decoder on the last page; page 0 supplies the
    // SourceMeta (size / orientation / ICC) and is O(1) to revisit.
    decoder
        .seek_to_image(0)
        .map_err(|error| map_tiff(path, error))?;
    let page = read_page_info(&mut decoder, path)?;
    let meta = source_meta(page_count, 0, page);
    Ok(Box::new(TiffSource {
        path: path.to_path_buf(),
        decoder,
        page_count,
        meta,
    }))
}

struct TiffSource {
    path: PathBuf,
    decoder: Decoder<BufReader<File>>,
    page_count: u32,
    meta: SourceMeta,
}

impl ImageSource for TiffSource {
    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    /// Read the page's IFD only: dimensions, Orientation (274) and ICC (34675).
    /// Tags are per-IFD; the crate does not inherit them from the previous page,
    /// so an omitted tag reads as the default (Normal orientation / no ICC).
    fn page_meta(&mut self, index: u32) -> Result<SourceMeta, ViewerError> {
        let slot = self.check_index(index)?;
        let path = &self.path;
        self.decoder
            .seek_to_image(slot)
            .map_err(|error| map_tiff(path, error))?;
        let page = read_page_info(&mut self.decoder, path)?;
        Ok(source_meta(self.page_count, index, page))
    }

    /// Decode one page as RGBA8. Each page may have its own size, orientation
    /// and ICC; the frame carries the page's orientation/ICC. Decoded pages are
    /// dropped immediately (v1.1 §3.7: no page cache, no prefetch).
    fn frame(&mut self, index: u32, _req: &RenderRequest) -> Result<Frame, ViewerError> {
        let slot = self.check_index(index)?;
        let path = &self.path;
        self.decoder
            .seek_to_image(slot)
            .map_err(|error| map_tiff(path, error))?;
        // Per-page 375 MP gate *before* allocating the scan (spec §3.8).
        let page = read_page_info(&mut self.decoder, path)?;
        let color = self
            .decoder
            .colortype()
            .map_err(|error| map_tiff(path, error))?;
        reject_variant(color)?;
        // Planar pages cannot be converted as interleaved samples. Reject before
        // decoding rather than reproduce v1's truncated first plane.
        if self.decoder.get_tag_u32(Tag::PlanarConfiguration).ok() == Some(2) {
            return Err(unsupported("planar configuration"));
        }
        let mut result = DecodingResult::U8(Vec::new());
        let layout = self
            .decoder
            .read_image_to_buffer(&mut result)
            .map_err(|error| map_decode_error(path, page.size, error))?;
        if layout.planes > 1 {
            return Err(unsupported("planar configuration"));
        }
        let rgba = match result {
            DecodingResult::U8(data) => convert_u8(&data, color, page.size)?,
            DecodingResult::U16(data) => convert_u16(&data, color, page.size)?,
            DecodingResult::F32(data) => convert_f32(&data, color, page.size)?,
            DecodingResult::U32(_) => return Err(unsupported("sample type u32")),
            DecodingResult::U64(_) => return Err(unsupported("sample type u64")),
            DecodingResult::F16(_) => return Err(unsupported("sample type f16")),
            DecodingResult::F64(_) => return Err(unsupported("sample type f64")),
            DecodingResult::I8(_) => return Err(unsupported("sample type i8")),
            DecodingResult::I16(_) => return Err(unsupported("sample type i16")),
            DecodingResult::I32(_) => return Err(unsupported("sample type i32")),
            DecodingResult::I64(_) => return Err(unsupported("sample type i64")),
        };
        Ok(frame(
            page.size.w,
            page.size.h,
            rgba,
            page.orientation,
            page.icc,
            None,
        ))
    }

    fn frame_scaled(
        &mut self,
        index: u32,
        target: u32,
        cancel: &Cancel<'_>,
    ) -> Result<Frame, ViewerError> {
        match self.stream_strips(index, target, cancel) {
            Ok(frame) => Ok(frame),
            Err(_) => self.frame(
                index,
                &RenderRequest {
                    max_dimension: Some(target),
                    quality: crate::core::DecodeQuality::Full,
                },
            ),
        }
    }
}

impl TiffSource {
    /// Stream the page strip by strip and box-average straight into the
    /// display buffer. Falls back to the whole-frame decode for layouts the
    /// crate cannot chunk (tiles, JPEG-compressed strips, 16-bit samples)
    /// (spec v1.2 §3.4 / S2).
    fn stream_strips(
        &mut self,
        index: u32,
        target: u32,
        cancel: &Cancel<'_>,
    ) -> Result<Frame, ViewerError> {
        let slot = self.check_index(index)?;
        let path = self.path.clone();
        self.decoder
            .seek_to_image(slot)
            .map_err(|error| map_tiff(&path, error))?;
        let page = read_page_info(&mut self.decoder, &path)?;
        let color = self
            .decoder
            .colortype()
            .map_err(|error| map_tiff(&path, error))?;
        reject_variant(color)?;
        if self.decoder.get_tag_u32(Tag::PlanarConfiguration).ok() == Some(2) {
            return Err(unsupported("planar configuration"));
        }
        let strips = self
            .decoder
            .strip_count()
            .map_err(|error| map_tiff(&path, error))?;
        if strips == 0 {
            return Err(unsupported("no strips"));
        }
        let src = page.size;
        let scale = (target.max(1) as f32 / src.w.max(src.h) as f32).min(1.0);
        let tw = ((src.w as f32 * scale).round() as u32).max(1);
        let th = ((src.h as f32 * scale).round() as u32).max(1);
        if tw >= src.w || th >= src.h {
            return Err(unsupported("no reduction"));
        }
        let pixels = tw as usize * th as usize;
        let mut sums = vec![0u64; pixels * 4];
        let mut counts = vec![0u32; pixels];
        let mut start_row: u32 = 0;
        for chunk in 0..strips {
            if cancel.cancelled() {
                break;
            }
            let (cw, ch) = self.decoder.chunk_data_dimensions(chunk);
            let data = match self
                .decoder
                .read_chunk(chunk)
                .map_err(|error| map_tiff(&path, error))?
            {
                DecodingResult::U8(data) => data,
                _ => return Err(unsupported("streaming sample type")),
            };
            let rgba = convert_u8(&data, color, Size::new(cw, ch))?;
            for row in 0..ch {
                let sy = start_row + row;
                if sy >= src.h {
                    break;
                }
                let ty = (sy as u64 * th as u64 / src.h as u64) as usize;
                if ty >= th as usize {
                    continue;
                }
                for x in 0..cw.min(src.w) {
                    let tx = (x as u64 * tw as u64 / src.w as u64) as usize;
                    if tx >= tw as usize {
                        continue;
                    }
                    let si = (row as usize * cw as usize + x as usize) * 4;
                    let di = (ty * tw as usize + tx) * 4;
                    for channel in 0..4 {
                        sums[di + channel] += u64::from(rgba[si + channel]);
                    }
                    counts[ty * tw as usize + tx] += 1;
                }
            }
            start_row = start_row.saturating_add(ch);
        }
        let mut out = vec![0u8; sums.len()];
        for (i, count) in counts.iter().enumerate() {
            let n = u64::from((*count).max(1));
            for channel in 0..4 {
                out[i * 4 + channel] = (sums[i * 4 + channel] / n) as u8;
            }
        }
        Ok(frame(tw, th, out, page.orientation, page.icc, None))
    }

    /// Page indexes are part of the public API contract: out of range is an
    /// internal error, not a corrupt file (v1.1 §3.6).
    fn check_index(&self, index: u32) -> Result<usize, ViewerError> {
        if index >= self.page_count {
            return Err(ViewerError::internal(format!(
                "TIFF page {index} out of range (0..{})",
                self.page_count
            )));
        }
        Ok(index as usize)
    }
}

fn open_decoder(path: &Path) -> Result<Decoder<BufReader<File>>, ViewerError> {
    let file = File::open(path).map_err(|error| io_error(path, &error))?;
    let decoder = Decoder::new(BufReader::new(file)).map_err(|error| map_tiff(path, error))?;
    let mut limits = Limits::default();
    limits.decoding_buffer_size = DECODED_BUDGET;
    limits.intermediate_buffer_size = DECODED_BUDGET;
    Ok(decoder.with_limits(limits))
}

/// Walk the IFD chain with `more_images` / `next_image`. Nothing is decoded and
/// the visited offsets stay indexed in the decoder, so later seeks are O(1).
fn count_pages(decoder: &mut Decoder<BufReader<File>>, path: &Path) -> Result<u32, ViewerError> {
    let mut count = 1u32;
    while decoder.more_images() {
        if count >= MAX_PAGES {
            // Stop at the guard instead of looping forever; the pages past the
            // cap are simply not addressable.
            break;
        }
        decoder
            .next_image()
            .map_err(|error| map_tiff(path, error))?;
        count += 1;
    }
    Ok(count)
}

struct PageInfo {
    size: Size,
    orientation: Orientation,
    icc: Option<Vec<u8>>,
}

/// Read metadata for the page the decoder is currently on. Never decodes pixels.
fn read_page_info(
    decoder: &mut Decoder<BufReader<File>>,
    path: &Path,
) -> Result<PageInfo, ViewerError> {
    let (width, height) = decoder
        .dimensions()
        .map_err(|error| map_tiff(path, error))?;
    let size = Size::new(width, height);
    check_size(size, Format::Tiff)?;
    let orientation = decoder
        .get_tag_u32(Tag::Orientation)
        .map(|value| Orientation::from_exif(u16::try_from(value).unwrap_or(1)))
        .unwrap_or(Orientation::Normal);
    // Missing or over-limit ICC reads collapse to None; the crate never carries
    // an ICC tag over from another page.
    let icc = decoder.get_tag_u8_vec(Tag::IccProfile).ok();
    Ok(PageInfo {
        size,
        orientation,
        icc,
    })
}

fn source_meta(page_count: u32, page: u32, info: PageInfo) -> SourceMeta {
    SourceMeta {
        format: Format::Tiff,
        frame_count: page_count,
        page,
        delays: Vec::new(),
        orientation: info.orientation,
        icc_profile: info.icc,
        capabilities: Capabilities {
            scalable_render: false,
            animation: false,
            multi_page: page_count > 1,
            // Multi-page TIFF is read-only; single-page keeps v1 editing (§6).
            editable: page_count == 1,
        },
        size: info.size,
    }
}

fn map_decode_error(path: &Path, size: Size, error: tiff::TiffError) -> ViewerError {
    match error {
        tiff::TiffError::LimitsExceeded => ViewerError::ResourceLimit {
            limit: "1.5 GB decoded",
            actual: size.area(),
        },
        other => map_tiff(path, other),
    }
}

/// v1.1 §3.6: unsupported variants are `Unsupported`, malformed/truncated data
/// and broken chains are `Corrupt`, and decoder misuse is `Internal`.
fn map_tiff(path: &Path, error: tiff::TiffError) -> ViewerError {
    use tiff::TiffError;

    match error {
        TiffError::UnsupportedError(inner) => unsupported(unsupported_detail(&inner)),
        TiffError::FormatError(inner) => corrupt(inner),
        TiffError::LimitsExceeded => ViewerError::ResourceLimit {
            limit: "1.5 GB decoded",
            actual: 0,
        },
        TiffError::IoError(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
            corrupt(error)
        }
        TiffError::IoError(error) => io_error(path, &error),
        TiffError::IntSizeError => corrupt("TIFF size exceeds platform limits"),
        TiffError::UsageError(error) => ViewerError::internal(error.to_string()),
    }
}

fn unsupported_detail(error: &tiff::TiffUnsupportedError) -> String {
    use tiff::tags::PhotometricInterpretation;
    use tiff::TiffUnsupportedError;

    match error {
        // Keep the v1 banner wording for the common Lab rejection.
        TiffUnsupportedError::InterpretationWithBits(PhotometricInterpretation::CIELab, _) => {
            "CIELab".to_owned()
        }
        other => other.to_string(),
    }
}

fn unsupported(detail: impl Into<String>) -> ViewerError {
    ViewerError::Unsupported {
        format: Format::Tiff,
        detail: detail.into(),
    }
}

fn reject_variant(color: ColorType) -> Result<(), ViewerError> {
    match color {
        ColorType::YCbCr(_) => Err(unsupported("YCbCr")),
        ColorType::Lab(_) => Err(unsupported("CIELab")),
        ColorType::Multiband { .. } => Err(unsupported("multiband")),
        _ => Ok(()),
    }
}

fn convert_u8(data: &[u8], color: ColorType, size: Size) -> Result<Vec<u8>, ViewerError> {
    convert(data, color, size)
}

fn convert_u16(data: &[u16], color: ColorType, size: Size) -> Result<Vec<u8>, ViewerError> {
    let bytes: Vec<u8> = data
        .iter()
        .map(|v| ((u32::from(*v) * 255) / 65535) as u8)
        .collect();
    convert(&bytes, color, size)
}

fn convert_f32(data: &[f32], color: ColorType, size: Size) -> Result<Vec<u8>, ViewerError> {
    let bytes: Vec<u8> = data
        .iter()
        .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect();
    convert(&bytes, color, size)
}

fn convert(data: &[u8], color: ColorType, size: Size) -> Result<Vec<u8>, ViewerError> {
    let channels = 1;
    let pixels = size.area() as usize;
    let mut out = Vec::with_capacity(pixels * 4);
    match color {
        ColorType::Gray(_) => {
            if data.len() < pixels * channels {
                return Err(corrupt("TIFF scan is truncated"));
            }
            for &v in &data[..pixels * channels] {
                out.extend_from_slice(&[v, v, v, 255]);
            }
        }
        ColorType::GrayA(_) => {
            if data.len() < pixels * 2 * channels {
                return Err(corrupt("TIFF scan is truncated"));
            }
            for px in data[..pixels * 2 * channels].chunks_exact(2 * channels) {
                out.extend_from_slice(&[px[0], px[0], px[0], px[channels]]);
            }
        }
        ColorType::RGB(_) | ColorType::Palette(_) => {
            if data.len() < pixels * 3 * channels {
                return Err(corrupt("TIFF scan is truncated"));
            }
            for px in data[..pixels * 3 * channels].chunks_exact(3 * channels) {
                out.extend_from_slice(&[px[0], px[channels], px[2 * channels], 255]);
            }
        }
        ColorType::RGBA(_) => {
            if data.len() < pixels * 4 * channels {
                return Err(corrupt("TIFF scan is truncated"));
            }
            for px in data[..pixels * 4 * channels].chunks_exact(4 * channels) {
                out.extend_from_slice(&[px[0], px[channels], px[2 * channels], px[3 * channels]]);
            }
        }
        ColorType::CMYK(_) | ColorType::CMYKA(_) => {
            let step = if matches!(color, ColorType::CMYKA(_)) {
                5
            } else {
                4
            };
            if data.len() < pixels * step * channels {
                return Err(corrupt("TIFF scan is truncated"));
            }
            for px in data[..pixels * step * channels].chunks_exact(step * channels) {
                let c = u32::from(px[0]);
                let m = u32::from(px[channels]);
                let y = u32::from(px[2 * channels]);
                let k = u32::from(px[3 * channels]);
                out.extend_from_slice(&[
                    ((255 - c) * (255 - k) / 255) as u8,
                    ((255 - m) * (255 - k) / 255) as u8,
                    ((255 - y) * (255 - k) / 255) as u8,
                    if step == 5 { px[4 * channels] } else { 255 },
                ]);
            }
        }
        ColorType::YCbCr(_) | ColorType::Lab(_) | ColorType::Multiband { .. } => {
            return Err(unsupported("photometric interpretation"));
        }
        _ => {
            return Err(unsupported("color type"));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use tempfile::tempdir;
    use tiff::encoder::{colortype, TiffEncoder};

    /// Scratch fixtures from the research branch; never copied into the repo.
    fn fixtures() -> Option<PathBuf> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".worktrees/_scratch/research-tiff/fixtures");
        dir.is_dir().then_some(dir)
    }

    fn fixture(name: &str) -> Option<PathBuf> {
        let path = fixtures()?.join(name);
        path.is_file().then_some(path)
    }

    fn open_path(path: &Path) -> Box<dyn ImageSource> {
        open(path, SourceMetadata::default()).expect("TIFF should open")
    }

    fn expect_unsupported(result: Result<Frame, ViewerError>, detail: &str) {
        match result {
            Err(ViewerError::Unsupported {
                format,
                detail: got,
            }) => {
                assert_eq!(format, Format::Tiff);
                assert_eq!(got, detail);
            }
            Ok(_) => panic!("expected Unsupported({detail}), got a frame"),
            Err(other) => panic!("expected Unsupported({detail}), got {other:?}"),
        }
    }

    /// Write a 2-page TIFF with different sizes, orientations and ICCs.
    fn write_multipage(path: &Path) {
        let file = File::create(path).unwrap();
        let mut encoder = TiffEncoder::new(std::io::BufWriter::new(file)).unwrap();
        {
            let mut image = encoder.new_image::<colortype::RGB8>(4, 3).unwrap();
            image.encoder().write_tag(Tag::Orientation, 1u16).unwrap();
            image
                .encoder()
                .write_tag(Tag::IccProfile, &b"icc-0"[..])
                .unwrap();
            image.write_data(&[10u8; 4 * 3 * 3]).unwrap();
        }
        {
            let mut image = encoder.new_image::<colortype::RGB8>(2, 5).unwrap();
            image.encoder().write_tag(Tag::Orientation, 6u16).unwrap();
            image
                .encoder()
                .write_tag(Tag::IccProfile, &b"icc-1-longer"[..])
                .unwrap();
            image.write_data(&[20u8; 2 * 5 * 3]).unwrap();
        }
        drop(encoder);
    }

    fn write_single(path: &Path, orientation: u16) {
        let file = File::create(path).unwrap();
        let mut encoder = TiffEncoder::new(std::io::BufWriter::new(file)).unwrap();
        {
            let mut image = encoder.new_image::<colortype::RGB8>(3, 2).unwrap();
            image
                .encoder()
                .write_tag(Tag::Orientation, orientation)
                .unwrap();
            image.write_data(&[30u8; 3 * 2 * 3]).unwrap();
        }
        drop(encoder);
    }

    /// Point the first IFD's next pointer at an offset far past EOF.
    fn poison_chain(path: &Path) {
        let mut bytes = std::fs::read(path).unwrap();
        let little = bytes.starts_with(b"II");
        let read_u32 = |bytes: &[u8], offset: usize| {
            let raw: [u8; 4] = bytes[offset..offset + 4].try_into().unwrap();
            if little {
                u32::from_le_bytes(raw)
            } else {
                u32::from_be_bytes(raw)
            }
        };
        let ifd = read_u32(&bytes, 4) as usize;
        let entries = if little {
            u16::from_le_bytes([bytes[ifd], bytes[ifd + 1]])
        } else {
            u16::from_be_bytes([bytes[ifd], bytes[ifd + 1]])
        };
        let next = ifd + 2 + usize::from(entries) * 12;
        let poison = if little {
            0xFFFF_FF00u32.to_le_bytes()
        } else {
            0xFFFF_FF00u32.to_be_bytes()
        };
        bytes[next..next + 4].copy_from_slice(&poison);
        std::fs::write(path, bytes).unwrap();
    }

    /// Rewrite ImageWidth/ImageLength so a tiny file describes an oversized page.
    fn patch_dimensions(path: &Path, width: u32, height: u32) {
        let mut bytes = std::fs::read(path).unwrap();
        let little = bytes.starts_with(b"II");
        let read_u16 = |bytes: &[u8], offset: usize| {
            let raw: [u8; 2] = bytes[offset..offset + 2].try_into().unwrap();
            if little {
                u16::from_le_bytes(raw)
            } else {
                u16::from_be_bytes(raw)
            }
        };
        let read_u32 = |bytes: &[u8], offset: usize| {
            let raw: [u8; 4] = bytes[offset..offset + 4].try_into().unwrap();
            if little {
                u32::from_le_bytes(raw)
            } else {
                u32::from_be_bytes(raw)
            }
        };
        let ifd = read_u32(&bytes, 4) as usize;
        for index in 0..usize::from(read_u16(&bytes, ifd)) {
            let entry = ifd + 2 + index * 12;
            let value = match read_u16(&bytes, entry) {
                256 => width,
                257 => height,
                _ => continue,
            };
            // The encoder writes both as inline LONG (type 4).
            let raw = if little {
                value.to_le_bytes()
            } else {
                value.to_be_bytes()
            };
            bytes[entry + 8..entry + 12].copy_from_slice(&raw);
        }
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn synthetic_pages_report_per_page_meta_and_pixels() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("multi.tif");
        write_multipage(&path);

        let mut source = open_path(&path);
        let meta = source.meta();
        assert_eq!(meta.format, Format::Tiff);
        assert_eq!(meta.frame_count, 2);
        assert_eq!(meta.page, 0);
        assert_eq!(meta.size, Size::new(4, 3));
        assert_eq!(meta.orientation, Orientation::Normal);
        assert_eq!(meta.icc_profile.as_deref(), Some(&b"icc-0"[..]));
        assert!(meta.capabilities.multi_page);
        assert!(!meta.capabilities.editable);
        assert!(!meta.capabilities.animation);
        assert!(!meta.capabilities.scalable_render);
        assert!(meta.delays.is_empty());

        let page0 = source.page_meta(0).unwrap();
        assert_eq!(page0.page, 0);
        assert_eq!(page0.frame_count, 2);
        assert_eq!(page0.size, Size::new(4, 3));
        assert_eq!(page0.orientation, Orientation::Normal);
        assert_eq!(page0.icc_profile.as_deref(), Some(&b"icc-0"[..]));

        let page1 = source.page_meta(1).unwrap();
        assert_eq!(page1.page, 1);
        assert_eq!(page1.frame_count, 2);
        assert_eq!(page1.size, Size::new(2, 5));
        assert_eq!(page1.orientation, Orientation::Rotate90);
        assert_eq!(page1.icc_profile.as_deref(), Some(&b"icc-1-longer"[..]));

        let frame0 = source.frame(0, &RenderRequest::default()).unwrap();
        assert_eq!(frame0.size(), Size::new(4, 3));
        assert_eq!(frame0.orientation, Orientation::Normal);
        assert_eq!(&frame0.rgba8[0..4], &[10, 10, 10, 255]);
        assert_eq!(frame0.rgba8.len(), 4 * 3 * 4);

        let frame1 = source.frame(1, &RenderRequest::default()).unwrap();
        assert_eq!(frame1.size(), Size::new(2, 5));
        assert_eq!(frame1.orientation, Orientation::Rotate90);
        assert_eq!(frame1.icc_profile.as_deref(), Some(&b"icc-1-longer"[..]));
        assert_eq!(&frame1.rgba8[0..4], &[20, 20, 20, 255]);

        // Revisiting a page after another seek works (no cached first frame).
        let again = source.frame(0, &RenderRequest::default()).unwrap();
        assert_eq!(&again.rgba8[0..4], &[10, 10, 10, 255]);

        let out_of_range = source.page_meta(2).unwrap_err();
        assert!(
            matches!(out_of_range, ViewerError::Internal { .. }),
            "{out_of_range:?}"
        );
        let out_of_range = source.frame(2, &RenderRequest::default()).unwrap_err();
        assert!(
            matches!(out_of_range, ViewerError::Internal { .. }),
            "{out_of_range:?}"
        );
    }

    #[test]
    fn synthetic_single_page_stays_editable() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("single.tif");
        write_single(&path, 6);

        let mut source = open_path(&path);
        let meta = source.meta();
        assert_eq!(meta.frame_count, 1);
        assert_eq!(meta.page, 0);
        assert_eq!(meta.size, Size::new(3, 2));
        assert_eq!(meta.orientation, Orientation::Rotate90);
        assert!(!meta.capabilities.multi_page);
        assert!(meta.capabilities.editable);

        let frame = source.frame(0, &RenderRequest::default()).unwrap();
        assert_eq!(frame.size(), Size::new(3, 2));
        assert_eq!(frame.orientation, Orientation::Rotate90);
        assert_eq!(&frame.rgba8[0..4], &[30, 30, 30, 255]);
        assert_eq!(
            source.page_meta(0).unwrap().orientation,
            Orientation::Rotate90
        );
        let out_of_range = source.frame(1, &RenderRequest::default()).unwrap_err();
        assert!(
            matches!(out_of_range, ViewerError::Internal { .. }),
            "{out_of_range:?}"
        );
    }

    #[test]
    fn broken_ifd_chain_is_corrupt_not_a_panic() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("poisoned.tif");
        write_multipage(&path);
        poison_chain(&path);

        match open(&path, SourceMetadata::default()) {
            Err(ViewerError::Corrupt { .. }) => {}
            Ok(_) => panic!("a broken IFD chain must not open"),
            Err(other) => panic!("expected Corrupt, got {other:?}"),
        }
    }

    #[test]
    fn truncated_header_is_corrupt() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("truncated.tif");
        std::fs::write(&path, b"II*\0\x08\0\0\0").unwrap();
        match open(&path, SourceMetadata::default()) {
            Err(ViewerError::Corrupt { .. }) => {}
            Ok(_) => panic!("a truncated TIFF must not open"),
            Err(other) => panic!("expected Corrupt, got {other:?}"),
        }
    }

    #[test]
    fn oversized_page_is_a_resource_limit() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("huge.tif");
        write_single(&path, 1);
        // 20_000 x 20_000 = 400 MP, above the 375 MP per-page gate.
        patch_dimensions(&path, 20_000, 20_000);
        match open(&path, SourceMetadata::default()) {
            Err(ViewerError::ResourceLimit { .. }) => {}
            Ok(_) => panic!("an oversized page must not open"),
            Err(other) => panic!("expected ResourceLimit, got {other:?}"),
        }
    }

    #[test]
    fn converts_v1_color_types_and_rejects_unsupported_ones() {
        let size = Size::new(2, 1);
        assert_eq!(
            convert_u8(&[1, 2], ColorType::Gray(8), size).unwrap(),
            [1, 1, 1, 255, 2, 2, 2, 255]
        );
        assert_eq!(
            convert_u8(&[1, 2, 3, 4, 5, 6], ColorType::RGB(8), size).unwrap(),
            [1, 2, 3, 255, 4, 5, 6, 255]
        );
        assert_eq!(
            convert_u8(&[1, 2, 3, 4, 5, 6, 7, 8], ColorType::RGBA(8), size).unwrap(),
            [1, 2, 3, 4, 5, 6, 7, 8]
        );
        assert!(matches!(
            convert_u8(&[1, 2], ColorType::RGB(8), size),
            Err(ViewerError::Corrupt { .. })
        ));
        assert!(reject_variant(ColorType::YCbCr(8)).is_err());
        assert!(reject_variant(ColorType::Lab(8)).is_err());
        assert!(reject_variant(ColorType::Multiband {
            bit_depth: 8,
            num_samples: 2
        })
        .is_err());
    }

    #[test]
    fn vary_fixture_has_per_page_meta_and_pixels() {
        let Some(path) = fixture("vary.tif") else {
            eprintln!("skipping vary.tif: research fixtures are absent");
            return;
        };
        let mut source = open_path(&path);
        let meta = source.meta();
        assert_eq!(meta.frame_count, 3);
        assert!(meta.capabilities.multi_page);
        assert!(!meta.capabilities.editable);
        assert_eq!(meta.size, Size::new(64, 64));
        assert_eq!(meta.orientation, Orientation::Normal);
        assert_eq!(meta.icc_profile.as_deref(), Some(&b"icc-A"[..]));

        let page1 = source.page_meta(1).unwrap();
        assert_eq!(page1.size, Size::new(128, 96));
        assert_eq!(page1.orientation, Orientation::Rotate90);
        assert_eq!(page1.icc_profile.as_deref(), Some(&b"icc-B-longer"[..]));

        let page2 = source.page_meta(2).unwrap();
        assert_eq!(page2.size, Size::new(32, 200));
        assert_eq!(page2.orientation, Orientation::Rotate180);
        assert!(page2.icc_profile.is_none());

        let frame1 = source.frame(1, &RenderRequest::default()).unwrap();
        assert_eq!(frame1.size(), Size::new(128, 96));
        assert_eq!(frame1.orientation, Orientation::Rotate90);
        assert_eq!(&frame1.rgba8[0..4], &[20, 20, 20, 255]);

        let frame2 = source.frame(2, &RenderRequest::default()).unwrap();
        assert_eq!(frame2.size(), Size::new(32, 200));
        assert_eq!(frame2.orientation, Orientation::Rotate180);
        assert!(frame2.icc_profile.is_none());
        assert_eq!(&frame2.rgba8[0..4], &[30, 30, 30, 255]);

        let err = source.page_meta(3).unwrap_err();
        assert!(matches!(err, ViewerError::Internal { .. }), "{err:?}");
    }

    #[test]
    fn pages100_fixture_counts_every_page() {
        let Some(path) = fixture("pages100.tif") else {
            eprintln!("skipping pages100.tif: research fixtures are absent");
            return;
        };
        let mut source = open_path(&path);
        assert_eq!(source.meta().frame_count, 100);
        assert!(source.meta().capabilities.multi_page);
        assert!(!source.meta().capabilities.editable);
        assert_eq!(source.page_meta(99).unwrap().size, Size::new(128, 128));

        let frame = source.frame(99, &RenderRequest::default()).unwrap();
        assert_eq!(frame.size(), Size::new(128, 128));
        assert_eq!(&frame.rgba8[0..4], &[0x40, 0x40, 0x40, 255]);

        let err = source.frame(100, &RenderRequest::default()).unwrap_err();
        assert!(matches!(err, ViewerError::Internal { .. }), "{err:?}");
    }

    #[test]
    fn unsupported_photometric_is_rejected_per_page() {
        let Some(ycbcr) = fixture("ycbcr.tif") else {
            eprintln!("skipping ycbcr.tif: research fixtures are absent");
            return;
        };
        let mut source = open_path(&ycbcr);
        assert_eq!(source.meta().frame_count, 2);
        // Page 0 is RGB and still decodes; page 1 is YCbCr and must not produce
        // Y/Cb/Cr bytes as if they were RGB.
        assert_eq!(
            &source.frame(0, &RenderRequest::default()).unwrap().rgba8[0..4],
            &[80, 80, 80, 255]
        );
        assert_eq!(source.page_meta(1).unwrap().size, Size::new(64, 64));
        expect_unsupported(source.frame(1, &RenderRequest::default()), "YCbCr");

        let Some(lab) = fixture("photo_lab.tif") else {
            eprintln!("skipping photo_lab.tif: research fixtures are absent");
            return;
        };
        let mut source = open_path(&lab);
        assert_eq!(source.meta().frame_count, 4);
        expect_unsupported(source.frame(2, &RenderRequest::default()), "CIELab");
        // Other pages remain accessible.
        assert_eq!(
            &source.frame(0, &RenderRequest::default()).unwrap().rgba8[0..4],
            &[0x70, 0x70, 0x70, 255]
        );
    }

    #[test]
    fn alpha_pages_decode_rgba_or_reject_gray_alpha() {
        let Some(path) = fixture("alpha.tif") else {
            eprintln!("skipping alpha.tif: research fixtures are absent");
            return;
        };
        let mut source = open_path(&path);
        assert_eq!(source.meta().frame_count, 3);
        let frame0 = source.frame(0, &RenderRequest::default()).unwrap();
        assert_eq!(&frame0.rgba8[0..4], &[40, 40, 40, 40]);
        expect_unsupported(source.frame(1, &RenderRequest::default()), "multiband");
        let frame2 = source.frame(2, &RenderRequest::default()).unwrap();
        assert_eq!(&frame2.rgba8[0..4], &[60, 60, 60, 60]);
    }

    #[test]
    fn cmyk_fixture_decodes_to_rgba() {
        let Some(path) = fixture("cmyk.tif") else {
            eprintln!("skipping cmyk.tif: research fixtures are absent");
            return;
        };
        let mut source = open_path(&path);
        assert_eq!(source.meta().frame_count, 1);
        assert!(source.meta().capabilities.editable);
        let frame = source.frame(0, &RenderRequest::default()).unwrap();
        assert_eq!(frame.size(), Size::new(32, 32));
        // 70% ink on every channel -> (255-70)^2/255 = 134.
        assert_eq!(&frame.rgba8[0..4], &[134, 134, 134, 255]);
    }
}
