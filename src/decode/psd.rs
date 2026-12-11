//! PSD composite via `psd` 0.3.5 (v1.1 spec §4.2, §4.7).
//!
//! Only the file's stored composite is read (`Psd::rgba()`); layer flattening
//! is never used, so blend modes, adjustment layers and layer effects cannot
//! affect what is displayed. The crate accepts far more than it decodes
//! correctly and panics on several malformed or unsupported inputs (truncated
//! section lengths, ZIP compression, 16-bit RGB), so the adapter runs its own
//! preflight parser first and fences the crate with `catch_unwind` (spec §3.6).
//!
//! Supported matrix: PSD v1, RGB (color mode 3), 8-bit, 3 or 4 channels, raw or
//! RLE compression, with a real composite. Everything else is `Unsupported`;
//! truncated/inconsistent files, a missing composite (1057
//! `hasRealMergedData == 0`) or a fully transparent composite are `Corrupt`;
//! >375 MP or an estimated decode above the 1.5 GB budget is `ResourceLimit`.

use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use psd::Psd;

use crate::core::{
    Capabilities, Format, Frame, ImageSource, Orientation, RenderRequest, Size, SourceMeta,
    ViewerError,
};

use super::metadata::SourceMetadata;
use super::{corrupt, frame, io_error, meta, MAX_PIXELS};

/// v1's decoded-memory budget: 1.5 GB (spec v1.1 §3.7).
const DECODED_BUDGET: u64 = 1_500_000_000;
/// PSD header section length.
const HEADER_LEN: usize = 26;
/// PSD signature (`8BPS`).
const SIGNATURE: &[u8; 4] = b"8BPS";
/// Version Info image resource; its `hasRealMergedData` flag is the reliable
/// "there is a composite" signal (Adobe PSD spec).
const VERSION_INFO_RESOURCE: u16 = 1057;

/// What the preflight parser has proven about a file before the crate sees it.
#[derive(Clone, Copy, Debug)]
struct Plan {
    width: u32,
    height: u32,
    channels: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Compression {
    Raw,
    Rle,
}

pub fn open(path: &Path, _metadata: SourceMetadata) -> Result<Box<dyn ImageSource>, ViewerError> {
    let (pixels, plan) = decode_file(path)?;
    Ok(Box::new(PsdSource::new(path.to_path_buf(), plan, pixels)))
}

struct PsdSource {
    path: PathBuf,
    meta: SourceMeta,
    /// Composite RGBA8 from `open`, handed out by the first `frame(0)`.
    pixels: Option<Vec<u8>>,
}

impl PsdSource {
    fn new(path: PathBuf, plan: Plan, pixels: Vec<u8>) -> PsdSource {
        let size = Size::new(plan.width, plan.height);
        PsdSource {
            path,
            meta: meta(
                Format::Psd,
                size,
                Orientation::Normal,
                None,
                1,
                Vec::new(),
                Capabilities::default(),
            ),
            pixels: Some(pixels),
        }
    }
}

impl ImageSource for PsdSource {
    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn frame(&mut self, index: u32, _req: &RenderRequest) -> Result<Frame, ViewerError> {
        if index != 0 {
            return Err(ViewerError::internal("PSD has a single frame"));
        }
        // `Fast` and `Full` are the same: PSD has no reduced decode, so the
        // request is ignored and the full composite is always returned.
        let pixels = match self.pixels.take() {
            Some(pixels) => pixels,
            None => decode_file(&self.path)?.0,
        };
        let size = self.meta.size;
        Ok(frame(
            size.w,
            size.h,
            pixels,
            Orientation::Normal,
            None,
            None,
        ))
    }
}

fn decode_file(path: &Path) -> Result<(Vec<u8>, Plan), ViewerError> {
    let bytes = std::fs::read(path).map_err(|error| io_error(path, &error))?;
    let plan = preflight(&bytes)?;
    let rgba = decode_composite(&bytes, &plan)?;
    Ok((rgba, plan))
}

/// Parse and fence the crate. Panics caused by known-but-unsupported input
/// (ZIP-compressed layers, unsupported slices resources) become `Unsupported`;
/// every other panic is treated as malformed input (`Corrupt`).
fn decode_composite(bytes: &[u8], plan: &Plan) -> Result<Vec<u8>, ViewerError> {
    let psd = catch_unwind(AssertUnwindSafe(|| Psd::from_bytes(bytes)))
        .map_err(map_panic)?
        .map_err(|error| corrupt(format!("PSD parse failed: {error}")))?;
    let rgba = catch_unwind(AssertUnwindSafe(|| psd.rgba())).map_err(map_panic)?;

    let expected = plan.width as usize * plan.height as usize * 4;
    if rgba.len() != expected {
        return Err(ViewerError::internal(format!(
            "PSD decoder produced {} bytes for a {expected}-byte frame",
            rgba.len()
        )));
    }
    if plan.channels == 4 && rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0) {
        return Err(corrupt("PSD composite is fully transparent"));
    }
    Ok(rgba)
}

fn map_panic(payload: Box<dyn Any + Send>) -> ViewerError {
    let message = panic_message(payload.as_ref());
    if message.contains("Zip compression currently unsupported") {
        unsupported("ZIP-compressed layers")
    } else if message.contains("Slices resource format") {
        unsupported(format!("slices resource ({message})"))
    } else {
        corrupt(format!("PSD parser panicked: {message}"))
    }
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown panic".to_owned()
    }
}

/// Validate everything the crate needs before calling it. On success the crate
/// receives a file the narrow matrix accepts, with all lengths in bounds, so
/// the remaining panic risk is limited to layer ZIP / slices resources.
fn preflight(bytes: &[u8]) -> Result<Plan, ViewerError> {
    if bytes.len() < HEADER_LEN {
        return Err(corrupt("PSD file is truncated before the 26-byte header"));
    }
    if &bytes[..4] != SIGNATURE {
        return Err(corrupt("not a PSD file (missing 8BPS signature)"));
    }

    let version = be_u16(bytes, 4).unwrap_or(0);
    match version {
        1 => {}
        2 => return Err(unsupported("PSB (PSD version 2) is not supported")),
        other => return Err(corrupt(format!("invalid PSD version {other}"))),
    }
    if bytes[6..12].iter().any(|&byte| byte != 0) {
        return Err(corrupt("PSD header reserved bytes are not zero"));
    }

    let channels = be_u16(bytes, 12).unwrap_or(0);
    let height = be_u32(bytes, 14).unwrap_or(0);
    let width = be_u32(bytes, 18).unwrap_or(0);
    let depth = be_u16(bytes, 22).unwrap_or(0);
    let color_mode = be_u16(bytes, 24).unwrap_or(0);

    // Header sanity first: values outside the PSD v1 limits are corrupt files,
    // not merely unsupported variants.
    if channels == 0 || channels > 56 {
        return Err(corrupt(format!("invalid PSD channel count {channels}")));
    }
    if width == 0 || height == 0 || width > 30_000 || height > 30_000 {
        return Err(corrupt(format!("invalid PSD dimensions {width}x{height}")));
    }
    let area = u64::from(width) * u64::from(height);
    if area > MAX_PIXELS {
        return Err(ViewerError::ResourceLimit {
            limit: "375 MP",
            actual: area,
        });
    }

    if depth != 8 {
        return if matches!(depth, 1 | 16 | 32) {
            Err(unsupported(format!("{depth}-bit depth")))
        } else {
            Err(corrupt(format!("invalid PSD depth {depth}")))
        };
    }
    if color_mode != 3 {
        return match color_mode_name(color_mode) {
            Some(name) => Err(unsupported(format!("{name} color mode"))),
            None => Err(corrupt(format!("invalid PSD color mode {color_mode}"))),
        };
    }
    if !(3..=4).contains(&channels) {
        return Err(unsupported(format!(
            "{channels} channels (spot channels are not supported)"
        )));
    }
    let channels = channels as u8;

    // Walk the three length-delimited sections before the image data. Every
    // declared length must fit inside the file; the crate slices unchecked and
    // would panic otherwise.
    let mut position = HEADER_LEN;
    let _ = read_section(bytes, &mut position)?;
    let resources_start = position;
    let resources_len = read_section(bytes, &mut position)?;
    let layer_mask_len = read_section(bytes, &mut position)?;

    let estimate = decode_estimate(
        bytes.len() as u64,
        u64::from(layer_mask_len),
        (bytes.len() - position) as u64,
        area,
    );
    if estimate > DECODED_BUDGET {
        return Err(ViewerError::ResourceLimit {
            limit: "PSD decode memory",
            actual: estimate,
        });
    }

    let has_real_merged_data = scan_image_resources(bytes, resources_start, resources_len)?;
    if has_real_merged_data == Some(false) {
        return Err(corrupt(
            "PSD has no composite image (resource 1057 hasRealMergedData=0)",
        ));
    }

    let image_data = &bytes[position..];
    if image_data.len() < 2 {
        return Err(corrupt("PSD has no image data (composite is missing)"));
    }
    let compression = be_u16(image_data, 0).unwrap_or(u16::MAX);
    let compression = match compression {
        0 => Compression::Raw,
        1 => Compression::Rle,
        2 | 3 => return Err(unsupported("ZIP compression is not supported")),
        other => return Err(corrupt(format!("invalid PSD compression method {other}"))),
    };

    match compression {
        Compression::Raw => {
            // Raw data is the last section: its length is fully determined by
            // the header. Extra or missing bytes would shift the channel
            // planes, so anything but an exact match is corrupt.
            let expected = 2 + area * u64::from(channels);
            if image_data.len() as u64 != expected {
                return Err(corrupt(format!(
                    "PSD raw image data length mismatch (expected {expected} bytes, found {})",
                    image_data.len()
                )));
            }
        }
        Compression::Rle => {
            let rows = u64::from(channels) * u64::from(height);
            let table_end = 2 + rows * 2;
            if (image_data.len() as u64) < table_end {
                return Err(corrupt(
                    "PSD RLE image data is truncated (scanline counts missing)",
                ));
            }
            validate_rle_table(image_data, rows as usize)?;
        }
    }

    Ok(Plan {
        width,
        height,
        channels,
    })
}

/// Estimated decode cost: input + layer/mask copy + image-data copy + RGBA
/// output (v1.1 spec §3.7).
fn decode_estimate(file_len: u64, layer_mask_len: u64, image_data_len: u64, area: u64) -> u64 {
    file_len
        .saturating_add(layer_mask_len)
        .saturating_add(image_data_len)
        .saturating_add(4 * area)
}

/// Read a 4-byte big-endian section length and advance past its payload.
fn read_section(bytes: &[u8], position: &mut usize) -> Result<u32, ViewerError> {
    let length =
        be_u32(bytes, *position).ok_or_else(|| corrupt("PSD section length field is truncated"))?;
    let start = *position + 4;
    let end = start
        .checked_add(length as usize)
        .ok_or_else(|| corrupt("PSD section length overflows"))?;
    if end > bytes.len() {
        return Err(corrupt(format!(
            "PSD section length {length} exceeds the file"
        )));
    }
    *position = end;
    Ok(length)
}

/// Walk the image resources section, validate its block framing and return the
/// `hasRealMergedData` flag of resource 1057 when present.
///
/// The crate's walk compares its absolute cursor position against the section
/// length and asserts afterwards, so malformed framing panics; proving the same
/// framing here keeps that panic unreachable.
fn scan_image_resources(
    bytes: &[u8],
    start: usize,
    length: u32,
) -> Result<Option<bool>, ViewerError> {
    let length = length as usize;
    let end = start + 4 + length;
    let mut rel = 4usize;
    let mut has_real_merged_data = None;

    while rel < length {
        let block = start + rel;
        // '8BIM' (4) + id (2) + one name length byte.
        if block + 7 > end {
            return Err(corrupt("PSD image resource block is truncated"));
        }
        if &bytes[block..block + 4] != b"8BIM" {
            return Err(corrupt("PSD image resource block has an invalid signature"));
        }
        let resource_id = be_u16(bytes, block + 4).unwrap_or(0);

        // Pascal name: one length byte, that many bytes, padded to even.
        let mut position = block + 6;
        let name_len = bytes[position] as usize;
        position += 1;
        position = position
            .checked_add(name_len)
            .ok_or_else(|| corrupt("PSD image resource name overflows"))?;
        if position > end {
            return Err(corrupt("PSD image resource name is truncated"));
        }
        if name_len.is_multiple_of(2) {
            position += 1;
        }
        if position + 4 > end {
            return Err(corrupt("PSD image resource length is truncated"));
        }

        let data_len = be_u32(bytes, position)
            .ok_or_else(|| corrupt("PSD image resource length is truncated"))?
            as usize;
        let data_start = position + 4;
        let padded_len = data_len
            .checked_add(data_len % 2)
            .ok_or_else(|| corrupt("PSD image resource length overflows"))?;
        let data_end = data_start
            .checked_add(padded_len)
            .ok_or_else(|| corrupt("PSD image resource length overflows"))?;
        if data_end > end {
            return Err(corrupt("PSD image resource data is truncated"));
        }

        if resource_id == VERSION_INFO_RESOURCE {
            if data_len < 5 {
                return Err(corrupt("PSD version info resource is truncated"));
            }
            let flag = bytes[data_start + 4] != 0;
            has_real_merged_data = Some(has_real_merged_data.unwrap_or(true) && flag);
        }

        rel = data_end - start;
    }

    if rel != end - start {
        return Err(corrupt("PSD image resources section is not block-aligned"));
    }
    Ok(has_real_merged_data)
}

/// Validate that the RLE scanline byte counts stay inside the image data the
/// crate is about to slice.
fn validate_rle_table(image_data: &[u8], rows: usize) -> Result<(), ViewerError> {
    let mut cursor = 2usize;
    let mut total = 2usize + rows * 2;
    for _ in 0..rows {
        let count = be_u16(image_data, cursor)
            .ok_or_else(|| corrupt("PSD RLE scanline table is truncated"))?
            as usize;
        cursor += 2;
        total += count;
        if total > image_data.len() {
            return Err(corrupt("PSD RLE image data is truncated"));
        }
    }
    Ok(())
}

fn color_mode_name(mode: u16) -> Option<&'static str> {
    match mode {
        0 => Some("Bitmap"),
        1 => Some("Grayscale"),
        2 => Some("Indexed"),
        4 => Some("CMYK"),
        7 => Some("Multichannel"),
        8 => Some("Duotone"),
        9 => Some("Lab"),
        _ => None,
    }
}

fn unsupported(detail: impl Into<String>) -> ViewerError {
    ViewerError::Unsupported {
        format: Format::Psd,
        detail: detail.into(),
    }
}

fn be_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let bytes = bytes.get(offset..offset + 2)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let bytes = bytes.get(offset..offset + 4)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::DecodeQuality;

    /// Fixtures live in the research worktree and are not part of the repo;
    /// missing fixtures skip instead of failing (acceptance §4.7).
    fn fixture(name: &str) -> Option<PathBuf> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".worktrees/_scratch/research-psd/fixtures")
            .join(name);
        if path.is_file() {
            Some(path)
        } else {
            eprintln!("skipping: fixture {name} is absent");
            None
        }
    }

    fn open_fixture(name: &str) -> Option<Box<dyn ImageSource>> {
        let path = fixture(name)?;
        Some(open(&path, SourceMetadata::default()).expect("PSD fixture should open"))
    }

    fn open_error(name: &str) -> Option<ViewerError> {
        let path = fixture(name)?;
        let result = catch_unwind(AssertUnwindSafe(|| open(&path, SourceMetadata::default())))
            .expect("PSD adapter must not panic on malformed input");
        match result {
            Ok(_) => panic!("expected {name} to be rejected"),
            Err(error) => Some(error),
        }
    }

    fn expected_rgb8() -> Vec<u8> {
        (0..8 * 8).flat_map(|_| [10, 20, 30, 255]).collect()
    }

    fn request(quality: DecodeQuality) -> RenderRequest {
        RenderRequest {
            max_dimension: Some(4),
            quality,
        }
    }

    #[test]
    fn rgb8_raw_opens_with_meta_and_pixels() {
        let Some(mut source) = open_fixture("rgb8-raw.psd") else {
            return;
        };
        let meta = source.meta().clone();
        assert_eq!(meta.format, Format::Psd);
        assert_eq!(meta.page, 0);
        assert_eq!(meta.frame_count, 1);
        assert!(meta.delays.is_empty());
        assert_eq!(meta.orientation, Orientation::Normal);
        assert!(meta.icc_profile.is_none());
        assert_eq!(meta.size, Size::new(8, 8));
        assert_eq!(meta.capabilities, Capabilities::default());
        assert!(!meta.capabilities.scalable_render);
        assert!(!meta.capabilities.animation);
        assert!(!meta.capabilities.multi_page);
        assert!(!meta.capabilities.editable);

        let frame = source.frame(0, &request(DecodeQuality::Full)).unwrap();
        assert_eq!((frame.width, frame.height), (8, 8));
        assert_eq!(frame.orientation, Orientation::Normal);
        assert!(frame.icc_profile.is_none());
        assert!(frame.delay.is_none());
        assert_eq!(frame.rgba8, expected_rgb8());

        // Fast == Full and a second frame(0) re-decodes the file.
        let fast = source.frame(0, &request(DecodeQuality::Fast)).unwrap();
        assert_eq!(fast.rgba8, expected_rgb8());

        let error = source.frame(1, &request(DecodeQuality::Fast)).unwrap_err();
        assert!(matches!(error, ViewerError::Internal { .. }), "{error:?}");
    }

    #[test]
    fn rgb8_rle_opens_with_pixels() {
        let Some(mut source) = open_fixture("rgb8-rle.psd") else {
            return;
        };
        assert_eq!(source.meta().size, Size::new(8, 8));
        let frame = source.frame(0, &request(DecodeQuality::Full)).unwrap();
        assert_eq!(frame.rgba8, expected_rgb8());
    }

    #[test]
    fn resource_only_metadata_does_not_block_open() {
        let Some(mut source) = open_fixture("meta-resources.psd") else {
            return;
        };
        let frame = source.frame(0, &request(DecodeQuality::Full)).unwrap();
        assert_eq!(frame.rgba8.len(), 8 * 8 * 4);
        assert_eq!(&frame.rgba8[..4], &[1, 2, 3, 255]);
        // ICC/EXIF/thumbnail resources are deliberately not read (spec §4.7).
        assert!(source.meta().icc_profile.is_none());
    }

    #[test]
    fn unsupported_variants_are_reported_as_unsupported() {
        let cases = [
            ("psb.psd", "PSB"),
            ("cmyk8.psd", "CMYK"),
            ("gray8-1ch.psd", "Grayscale"),
            ("rgb16-raw.psd", "16-bit"),
            ("rgb8-zip.psd", "ZIP"),
            ("rgb8-5ch.psd", "channel"),
        ];
        for (name, needle) in cases {
            let Some(error) = open_error(name) else {
                continue;
            };
            match error {
                ViewerError::Unsupported { format, detail } => {
                    assert_eq!(format, Format::Psd, "{name}");
                    assert!(
                        detail.to_lowercase().contains(&needle.to_lowercase()),
                        "{name}: detail {detail:?} should mention {needle:?}"
                    );
                }
                other => panic!("{name} should be Unsupported, got {other:?}"),
            }
        }
    }

    #[test]
    fn missing_or_truncated_composite_is_corrupt_and_never_panics() {
        for name in [
            "nocomposite-empty.psd",
            "nocomposite-truncated.psd",
            "alpha-zero.psd",
        ] {
            let Some(error) = open_error(name) else {
                continue;
            };
            assert!(
                matches!(error, ViewerError::Corrupt { .. }),
                "{name} should be Corrupt, got {error:?}"
            );
        }
    }

    #[test]
    fn twenty_four_megapixel_rle_stays_within_budget() {
        let Some(path) = fixture("rgb24mp-rle.psd") else {
            return;
        };
        let file_len = std::fs::metadata(&path).expect("fixture metadata").len();
        let estimate = decode_estimate(file_len, 0, file_len, 6000 * 4000);
        assert!(
            estimate <= DECODED_BUDGET,
            "24 MP estimate {estimate} exceeds the budget"
        );

        let mut source = open(&path, SourceMetadata::default()).expect("24 MP PSD should open");
        assert_eq!(source.meta().size, Size::new(6000, 4000));
        let frame = source.frame(0, &request(DecodeQuality::Full)).unwrap();
        assert_eq!(frame.rgba8.len(), 6000 * 4000 * 4);
        assert_eq!(&frame.rgba8[..4], &[0x40, 0x80, 0xC0, 255]);
        let last = frame.rgba8.len() - 4;
        assert_eq!(&frame.rgba8[last..], &[0x40, 0x80, 0xC0, 255]);
    }

    // --- synthetic headers: exerce the preflight parser without the crate ---

    fn header(width: u32, height: u32, depth: u16, mode: u16, channels: u16) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(SIGNATURE);
        bytes.extend_from_slice(&1u16.to_be_bytes());
        bytes.extend_from_slice(&[0; 6]);
        bytes.extend_from_slice(&channels.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&depth.to_be_bytes());
        bytes.extend_from_slice(&mode.to_be_bytes());
        bytes
    }

    fn section(data: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(data.len() as u32).to_be_bytes());
        bytes.extend_from_slice(data);
        bytes
    }

    fn version_info_resource(flag: u8) -> Vec<u8> {
        let mut data = 1u32.to_be_bytes().to_vec();
        data.push(flag);
        let mut block = Vec::new();
        block.extend_from_slice(b"8BIM");
        block.extend_from_slice(&VERSION_INFO_RESOURCE.to_be_bytes());
        block.extend_from_slice(&[0, 0]); // empty Pascal name plus pad
        block.extend_from_slice(&(data.len() as u32).to_be_bytes());
        block.extend_from_slice(&data);
        block.push(0); // resource data padded to even
        block
    }

    fn synthetic_raw(width: u32, height: u32, channels: u16, resources: &[u8]) -> Vec<u8> {
        let mut bytes = header(width, height, 8, 3, channels);
        bytes.extend(section(&[]));
        bytes.extend(section(resources));
        bytes.extend(section(&[]));
        bytes.extend_from_slice(&0u16.to_be_bytes());
        bytes.extend(std::iter::repeat_n(
            7u8,
            width as usize * height as usize * channels as usize,
        ));
        bytes
    }

    #[test]
    fn preflight_accepts_a_minimal_raw_file() {
        let bytes = synthetic_raw(8, 8, 3, &[]);
        let plan = preflight(&bytes).expect("minimal RGB8 raw should pass");
        assert_eq!((plan.width, plan.height, plan.channels), (8, 8, 3));
    }

    #[test]
    fn preflight_rejects_wrong_signature_and_truncation() {
        let mut bytes = synthetic_raw(8, 8, 3, &[]);
        bytes[0] = b'X';
        assert!(matches!(
            preflight(&bytes),
            Err(ViewerError::Corrupt { .. })
        ));
        assert!(matches!(
            preflight(&bytes[..10]),
            Err(ViewerError::Corrupt { .. })
        ));
    }

    #[test]
    fn preflight_rejects_psb_as_unsupported() {
        let mut bytes = synthetic_raw(8, 8, 3, &[]);
        bytes[4..6].copy_from_slice(&2u16.to_be_bytes());
        assert!(matches!(
            preflight(&bytes),
            Err(ViewerError::Unsupported {
                format: Format::Psd,
                ..
            })
        ));
    }

    #[test]
    fn preflight_rejects_unsupported_matrix() {
        for (depth, mode, channels) in [(16, 3, 3), (1, 3, 3), (8, 4, 4), (8, 1, 1), (8, 3, 5)] {
            let mut bytes = header(8, 8, depth, mode, channels);
            bytes.extend(section(&[]));
            bytes.extend(section(&[]));
            bytes.extend(section(&[]));
            let error = preflight(&bytes).expect_err("variant should be rejected");
            assert!(
                matches!(
                    error,
                    ViewerError::Unsupported {
                        format: Format::Psd,
                        ..
                    }
                ),
                "depth {depth} mode {mode} channels {channels}: {error:?}"
            );
        }
    }

    #[test]
    fn preflight_gates_pixels_and_memory() {
        // 30,000² = 900 MP is over the 375 MP gate before any section is read.
        let wide = header(30_000, 30_000, 8, 3, 3);
        assert!(matches!(
            preflight(&wide),
            Err(ViewerError::ResourceLimit {
                limit: "375 MP",
                ..
            })
        ));
        assert!(decode_estimate(1_400_000_000, 200_000_000, 100_000_000, 0) > DECODED_BUDGET);
        assert!(decode_estimate(1_152_040, 0, 1_152_002, 24_000_000) <= DECODED_BUDGET);
    }

    #[test]
    fn preflight_rejects_short_raw_image_data() {
        let mut bytes = synthetic_raw(8, 8, 3, &[]);
        bytes.truncate(bytes.len() - 1);
        assert!(matches!(
            preflight(&bytes),
            Err(ViewerError::Corrupt { .. })
        ));
    }

    #[test]
    fn preflight_validates_rle_scanline_counts() {
        let mut good = header(8, 8, 8, 3, 3);
        good.extend(section(&[]));
        good.extend(section(&[]));
        good.extend(section(&[]));
        good.extend_from_slice(&1u16.to_be_bytes());
        good.extend_from_slice(&[0u8; 3 * 8 * 2]); // all rows empty
        assert!(preflight(&good).is_ok());

        let mut bad = good.clone();
        // First scanline claims 4 bytes but no RLE payload follows.
        bad[HEADER_LEN + 12 + 2] = 4;
        assert!(matches!(preflight(&bad), Err(ViewerError::Corrupt { .. })));
    }

    #[test]
    fn preflight_reads_version_info_has_real_merged_data() {
        let resources = version_info_resource(1);
        let bytes = synthetic_raw(8, 8, 3, &resources);
        assert!(preflight(&bytes).is_ok());

        let resources = version_info_resource(0);
        let bytes = synthetic_raw(8, 8, 3, &resources);
        let error = preflight(&bytes).expect_err("hasRealMergedData=0 must be corrupt");
        let ViewerError::Corrupt { detail } = error else {
            panic!("expected Corrupt, got {error:?}");
        };
        assert!(detail.contains("hasRealMergedData"));
    }

    #[test]
    fn preflight_rejects_malformed_resource_framing() {
        // The section length covers bytes that do not form a complete block.
        let mut bytes = header(8, 8, 8, 3, 3);
        bytes.extend(section(&[]));
        bytes.extend(section(&[0u8; 6]));
        bytes.extend(section(&[]));
        bytes.extend_from_slice(&0u16.to_be_bytes());
        bytes.extend(std::iter::repeat_n(7u8, 8 * 8 * 3));
        assert!(matches!(
            preflight(&bytes),
            Err(ViewerError::Corrupt { .. })
        ));
    }

    #[test]
    fn preflight_rejects_zip_compression() {
        let mut bytes = header(8, 8, 8, 3, 3);
        bytes.extend(section(&[]));
        bytes.extend(section(&[]));
        bytes.extend(section(&[]));
        bytes.extend_from_slice(&2u16.to_be_bytes());
        bytes.extend_from_slice(&[0u8; 32]);
        assert!(matches!(
            preflight(&bytes),
            Err(ViewerError::Unsupported {
                format: Format::Psd,
                ..
            })
        ));
    }

    #[test]
    fn malformed_layer_section_panic_is_fenced_as_corrupt() {
        // Preflight only checks that the declared layer/mask section fits; the
        // crate then panics reading it. The adapter must turn that into Corrupt
        // without unwinding into the engine (spec §3.6).
        let mut bytes = header(8, 8, 8, 3, 3);
        bytes.extend(section(&[]));
        bytes.extend(section(&[]));
        bytes.extend(section(&[0, 0]));
        bytes.extend_from_slice(&0u16.to_be_bytes());
        bytes.extend(std::iter::repeat_n(7u8, 8 * 8 * 3));
        let plan = preflight(&bytes).expect("section lengths alone pass preflight");
        let result = catch_unwind(AssertUnwindSafe(|| decode_composite(&bytes, &plan)))
            .expect("the crate panic must be caught by the adapter");
        match result {
            Err(ViewerError::Corrupt { .. }) => {}
            other => panic!("expected Corrupt from a parser panic, got {other:?}"),
        }
    }

    #[test]
    fn unsupported_slices_resource_panic_maps_to_unsupported() {
        let mut block = Vec::new();
        block.extend_from_slice(b"8BIM");
        block.extend_from_slice(&1050u16.to_be_bytes());
        block.extend_from_slice(&[0, 0]); // empty Pascal name plus pad
        block.extend_from_slice(&4u32.to_be_bytes());
        block.extend_from_slice(&5i32.to_be_bytes()); // unsupported slices version
        let bytes = synthetic_raw(8, 8, 3, &block);
        let plan = preflight(&bytes).expect("resource framing is valid");
        let result = catch_unwind(AssertUnwindSafe(|| decode_composite(&bytes, &plan)))
            .expect("the crate panic must be caught by the adapter");
        match result {
            Err(ViewerError::Unsupported { format, detail }) => {
                assert_eq!(format, Format::Psd);
                assert!(detail.contains("slices"), "detail: {detail:?}");
            }
            other => panic!("expected Unsupported for slices, got {other:?}"),
        }
    }
}
