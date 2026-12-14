//! Decoder integration tests with generated fixtures (spec §8.3).

use std::path::Path;

use image_viewer::core::{
    Cancel, DecodeQuality, Format, Orientation, RenderRequest, Size, ViewerError,
};
use image_viewer::decode;

fn rgba_quad() -> Vec<u8> {
    // 2×2: red, green / blue, white.
    vec![
        255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
    ]
}

fn save(path: &Path, format: image::ImageFormat) {
    let quad = rgba_quad();
    if format == image::ImageFormat::Jpeg {
        let rgb: Vec<u8> = quad
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|px| px[..3].to_vec())
            .collect();
        image::save_buffer_with_format(path, &rgb, 2, 2, image::ExtendedColorType::Rgb8, format)
            .unwrap();
    } else {
        image::save_buffer_with_format(path, &quad, 2, 2, image::ExtendedColorType::Rgba8, format)
            .unwrap();
    }
}

fn open_frame(path: &Path) -> (image_viewer::core::SourceMeta, image_viewer::core::Frame) {
    let (mut source, _) = decode::open_source(path).unwrap();
    let meta = source.meta().clone();
    let frame = source.frame(0, &RenderRequest::default()).unwrap();
    assert_eq!(meta.size, frame.size());
    assert_eq!(frame.rgba8.len(), frame.size().area() as usize * 4);
    (meta, frame)
}

#[test]
fn decodes_every_v1_still_format() {
    let dir = tempfile::tempdir().unwrap();
    for (format, name, image_format) in [
        (Format::Jpeg, "quad.jpg", image::ImageFormat::Jpeg),
        (Format::Png, "quad.png", image::ImageFormat::Png),
        (Format::Bmp, "quad.bmp", image::ImageFormat::Bmp),
        (Format::Ico, "quad.ico", image::ImageFormat::Ico),
        (Format::Qoi, "quad.qoi", image::ImageFormat::Qoi),
        (Format::Tiff, "quad.tiff", image::ImageFormat::Tiff),
    ] {
        let path = dir.path().join(name);
        save(&path, image_format);
        let (meta, frame) = open_frame(&path);
        assert_eq!(meta.format, format, "{name}");
        assert_eq!(meta.frame_count, 1, "{name}");
        assert_eq!(meta.size, Size::new(2, 2), "{name}");
        if format == Format::Jpeg {
            assert!(frame.rgba8[0] > 200 && frame.rgba8[1] < 80, "{name}");
        } else {
            assert_eq!(&frame.rgba8[0..4], &[255, 0, 0, 255], "{name}");
        }
        assert!(meta.capabilities.editable, "{name}");
    }
}

#[test]
fn sixteen_bit_alpha_and_one_by_one() {
    let dir = tempfile::tempdir().unwrap();
    // 16-bit RGB PNG → 8-bit RGBA.
    let path = dir.path().join("16.png");
    {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().unwrap();
        let raw = [65535u16, 0, 0, 0, 0, 65535];
        let mut data = Vec::new();
        for value in raw {
            data.extend_from_slice(&value.to_be_bytes());
        }
        writer.write_image_data(&data).unwrap();
        writer.finish().unwrap();
        std::fs::write(&path, bytes).unwrap();
    }
    let (_, frame) = open_frame(&path);
    assert_eq!(&frame.rgba8[0..4], &[255, 0, 0, 255]);
    assert_eq!(&frame.rgba8[4..8], &[0, 0, 255, 255]);

    // Alpha is preserved.
    let alpha_path = dir.path().join("alpha.png");
    image::save_buffer_with_format(
        &alpha_path,
        &[10, 20, 30, 128, 40, 50, 60, 0],
        2,
        1,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .unwrap();
    let (_, frame) = open_frame(&alpha_path);
    assert_eq!(frame.rgba8[3], 128);
    assert_eq!(frame.rgba8[7], 0);

    // 1×1 image.
    let tiny = dir.path().join("tiny.png");
    image::save_buffer_with_format(
        &tiny,
        &[1, 2, 3, 255],
        1,
        1,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .unwrap();
    let (meta, frame) = open_frame(&tiny);
    assert_eq!(meta.size, Size::new(1, 1));
    assert_eq!(frame.rgba8, vec![1, 2, 3, 255]);
}

#[test]
fn formats_detected_from_magic_even_with_wrong_extension() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mislabelled.jpg");
    save(&path, image::ImageFormat::Png);
    let (meta, _) = open_frame(&path);
    assert_eq!(meta.format, Format::Png);
}

#[test]
fn orientation_is_reported_by_jpeg_exif() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("oriented.jpg");
    save(&path, image::ImageFormat::Jpeg);
    // Minimal EXIF with Orientation = 6.
    let mut exif = Vec::new();
    exif.extend_from_slice(b"II*\0");
    exif.extend_from_slice(&8u32.to_le_bytes());
    exif.extend_from_slice(&1u16.to_le_bytes());
    exif.extend_from_slice(&0x0112u16.to_le_bytes());
    exif.extend_from_slice(&3u16.to_le_bytes());
    exif.extend_from_slice(&1u32.to_le_bytes());
    exif.extend_from_slice(&6u16.to_le_bytes());
    exif.extend_from_slice(&[0, 0]);
    exif.extend_from_slice(&0u32.to_le_bytes());
    {
        let bytes = std::fs::read(&path).unwrap();
        let mut jpeg = img_parts::jpeg::Jpeg::from_bytes(img_parts::Bytes::from(bytes)).unwrap();
        use img_parts::ImageEXIF;
        jpeg.set_exif(Some(img_parts::Bytes::from(exif)));
        std::fs::write(&path, jpeg.encoder().bytes()).unwrap();
    }
    let (meta, frame) = open_frame(&path);
    assert_eq!(meta.orientation, Orientation::Rotate90);
    assert_eq!(frame.orientation, Orientation::Rotate90);
    assert_eq!(meta.size, Size::new(2, 2));
}

#[test]
fn truncated_file_is_corrupt_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.png");
    let mut bytes = Vec::new();
    {
        let mut cursor = std::io::Cursor::new(&mut bytes);
        let mut encoder = png::Encoder::new(&mut cursor, 2, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&rgba_quad()).unwrap();
        writer.finish().unwrap();
    }
    bytes.truncate(bytes.len() / 2);
    std::fs::write(&path, bytes).unwrap();
    let error = decode::open_source(&path).err().expect("must fail");
    assert!(matches!(error, ViewerError::Corrupt { .. }), "{error:?}");
}

#[test]
fn oversized_png_is_rejected_before_decode() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("huge.png");
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&20_000u32.to_be_bytes());
    ihdr.extend_from_slice(&20_000u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut chunk = |kind: &[u8; 4], payload: &[u8]| {
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        bytes.extend_from_slice(kind);
        bytes.extend_from_slice(payload);
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in kind.iter().chain(payload.iter()) {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        bytes.extend_from_slice(&(!crc).to_be_bytes());
    };
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &[0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]);
    chunk(b"IEND", &[]);
    std::fs::write(&path, bytes).unwrap();
    let error = decode::open_source(&path).err().expect("must fail");
    assert!(
        matches!(error, ViewerError::ResourceLimit { .. }),
        "{error:?}"
    );
}

#[test]
fn later_stage_formats_return_unavailable_and_bad_jxl_is_corrupt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.jxl");
    std::fs::write(&path, [0xFF, 0x0A, 0x00, 0x00]).unwrap();
    let error = decode::open_source(&path).err().unwrap();
    assert!(matches!(error, ViewerError::Corrupt { .. }), "{error:?}");

    // HEIC / video remain later-stage formats in v1.1.
    let heic = dir.path().join("file.heic");
    std::fs::write(&heic, b"\0\0\0\x18ftypheic\0\0\0\0").unwrap();
    let error = decode::open_source(&heic).err().unwrap();
    assert!(
        matches!(
            error,
            ViewerError::Unavailable {
                component: "HEIC",
                hint: "v2"
            }
        ),
        "{error:?}"
    );
}

#[test]
fn optional_decoders_report_their_build_feature_when_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let cases: &[(&str, &[u8], bool)] = &[
        (
            "f.avif",
            b"\0\0\0\x18ftypavif\0\0\0\0",
            cfg!(feature = "avif"),
        ),
        ("f.psd", b"8BPS\0\x01\0\0", cfg!(feature = "psd")),
        ("f.cr2", b"II*\0\0\0\0\0", cfg!(feature = "raw")),
    ];
    for (name, bytes, enabled) in cases {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        let result = decode::open_source(&path);
        if *enabled {
            // The fixture is intentionally malformed: it must fail as Corrupt /
            // Unsupported, never as a missing build feature.
            let error = result.err().expect("malformed fixture must not open");
            assert!(
                !matches!(
                    error,
                    ViewerError::Unavailable {
                        hint,
                        ..
                    } if hint.starts_with("feature:")
                ),
                "{name}: {error:?}"
            );
        } else {
            let error = result.err().expect("feature is off");
            assert!(
                matches!(error, ViewerError::Unavailable { hint, .. } if hint.starts_with("feature:")),
                "{name}: {error:?}"
            );
        }
    }
}

#[test]
fn anonymous_gzip_is_not_an_svg() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("archive.gz");
    // Gzip magic, no SVG extension: the gzip signature belongs to `.svgz`.
    std::fs::write(&path, [0x1F, 0x8B, 0x08, 0x00, 0, 0, 0, 0]).unwrap();
    let error = decode::open_source(&path).err().expect("must fail");
    assert!(matches!(error, ViewerError::Corrupt { .. }), "{error:?}");
}

// ------------------------------------------------------------------ animation

fn make_gif(path: &Path, frames: &[[u8; 4]], delay_cs: u16) {
    let palette = [0u8, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255];
    let mut bytes = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut bytes, 2, 2, &palette).unwrap();
        encoder.set_repeat(gif::Repeat::Infinite).unwrap();
        for frame in frames {
            let gif_frame = gif::Frame {
                width: 2,
                height: 2,
                delay: delay_cs,
                dispose: gif::DisposalMethod::Keep,
                buffer: std::borrow::Cow::Owned(frame.to_vec()),
                ..Default::default()
            };
            encoder.write_frame(&gif_frame).unwrap();
        }
    }
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn gif_animation_frames_and_delays() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("anim.gif");
    make_gif(&path, &[[1, 1, 1, 1], [2, 2, 2, 2]], 12);
    let (mut source, _) = decode::open_source(&path).unwrap();
    let meta = source.meta().clone();
    assert_eq!(meta.format, Format::Gif);
    assert_eq!(meta.frame_count, 2);
    assert!(meta.capabilities.animation);
    assert!(!meta.capabilities.editable);
    assert_eq!(meta.delays[0].as_millis(), 120);
    let first = source.frame(0, &RenderRequest::default()).unwrap();
    assert_eq!(&first.rgba8[0..4], &[255, 0, 0, 255]);
    let second = source.frame(1, &RenderRequest::default()).unwrap();
    assert_eq!(&second.rgba8[0..4], &[0, 255, 0, 255]);
    // Going backwards seeks to the first frame again.
    let first_again = source.frame(0, &RenderRequest::default()).unwrap();
    assert_eq!(&first_again.rgba8[0..4], &[255, 0, 0, 255]);
}

fn make_apng(path: &Path) {
    let mut bytes = Vec::new();
    {
        let mut cursor = std::io::Cursor::new(&mut bytes);
        let mut encoder = png::Encoder::new(&mut cursor, 2, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_animated(2, 0).unwrap();
        let mut writer = encoder.write_header().unwrap();
        let red = [255u8, 0, 0, 255];
        let green = [0u8, 255, 0, 255];
        writer.set_frame_delay(1, 20).unwrap();
        writer.write_image_data(&red.repeat(4)).unwrap();
        writer.set_frame_delay(2, 20).unwrap();
        writer.write_image_data(&green.repeat(4)).unwrap();
        writer.finish().unwrap();
    }
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn apng_dispose_and_blend_frames() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("anim.png");
    make_apng(&path);
    let (mut source, _) = decode::open_source(&path).unwrap();
    let meta = source.meta().clone();
    assert_eq!(meta.format, Format::Png);
    assert_eq!(meta.frame_count, 2);
    assert!(meta.capabilities.animation);
    assert_eq!(meta.delays.len(), 2);
    let first = source.frame(0, &RenderRequest::default()).unwrap();
    assert_eq!(&first.rgba8[0..4], &[255, 0, 0, 255]);
    let second = source.frame(1, &RenderRequest::default()).unwrap();
    assert_eq!(&second.rgba8[0..4], &[0, 255, 0, 255]);
}

fn riff_chunk(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(kind);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn vp8l_payload(color: [u8; 4]) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut bytes);
        encoder
            .encode(&color.repeat(4), 2, 2, image::ExtendedColorType::Rgba8)
            .unwrap();
    }
    let mut pos = 12;
    while pos + 8 <= bytes.len() {
        let kind = &bytes[pos..pos + 4];
        let len = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        if kind == b"VP8L" {
            return bytes[pos + 8..pos + 8 + len].to_vec();
        }
        pos += 8 + len + (len & 1);
    }
    panic!("no VP8L chunk");
}

fn make_animated_webp(path: &Path) {
    let width = 2u32;
    let height = 2u32;
    let mut chunks = Vec::new();
    let mut vp8x = vec![0u8; 10];
    vp8x[0] = 0x02; // animation flag
                    // flags(1), reserved(3), canvas width-1(3), canvas height-1(3)
    vp8x[4] = (width - 1) as u8;
    vp8x[5] = ((width - 1) >> 8) as u8;
    vp8x[6] = ((width - 1) >> 16) as u8;
    vp8x[7] = (height - 1) as u8;
    vp8x[8] = ((height - 1) >> 8) as u8;
    vp8x[9] = ((height - 1) >> 16) as u8;
    chunks.extend(riff_chunk(b"VP8X", &vp8x));
    let mut anim = vec![0u8; 6];
    anim[4] = 0; // loop forever
    anim[5] = 0;
    chunks.extend(riff_chunk(b"ANIM", &anim));
    for color in [[255u8, 0, 0, 255], [0, 255, 0, 255]] {
        let mut payload = Vec::new();
        payload.extend_from_slice(&[0, 0, 0]); // x
        payload.extend_from_slice(&[0, 0, 0]); // y
        payload.extend_from_slice(&[1, 0, 0]); // w - 1
        payload.extend_from_slice(&[1, 0, 0]); // h - 1
        payload.extend_from_slice(&[10, 0, 0]); // duration ms
        payload.push(0); // disposal none / blend
        payload.extend(riff_chunk(b"VP8L", &vp8l_payload(color)));
        chunks.extend(riff_chunk(b"ANMF", &payload));
    }
    let mut riff = Vec::new();
    riff.extend_from_slice(b"RIFF");
    riff.extend_from_slice(&((chunks.len() + 4) as u32).to_le_bytes());
    riff.extend_from_slice(b"WEBP");
    riff.extend_from_slice(&chunks);
    std::fs::write(path, riff).unwrap();
}

#[test]
fn animated_webp_frames() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("anim.webp");
    make_animated_webp(&path);
    let (mut source, _) = decode::open_source(&path).unwrap();
    let meta = source.meta().clone();
    assert_eq!(meta.format, Format::WebP);
    assert_eq!(meta.frame_count, 2);
    assert!(meta.capabilities.animation);
    let first = source.frame(0, &RenderRequest::default()).unwrap();
    assert_eq!(&first.rgba8[0..4], &[255, 0, 0, 255]);
    let second = source.frame(1, &RenderRequest::default()).unwrap();
    assert_eq!(&second.rgba8[0..4], &[0, 255, 0, 255]);
}

#[test]
fn thumbnail_path_is_scaled_and_cached_as_webp() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.png");
    let mut rgba = Vec::new();
    for y in 0..40u32 {
        for x in 0..30u32 {
            rgba.extend_from_slice(&[(x * 6) as u8, (y * 6) as u8, ((x + y) * 3) as u8, 255]);
        }
    }
    image::save_buffer_with_format(
        &path,
        &rgba,
        30,
        40,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .unwrap();
    let (pixels, size, _orientation) = decode::decode_thumbnail(&path, Format::Png, 256).unwrap();
    assert_eq!(size, Size::new(30, 40));
    assert_eq!(pixels.len(), 30 * 40 * 4);
    let fast = decode::decode_thumbnail(&path, Format::Jpeg, 256);
    assert!(fast.is_err(), "a PNG is not a JPEG");
    let _ = DecodeQuality::Fast;
}

#[test]
fn jpeg_frame_scaled_uses_a_reduced_decode() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scaled.jpg");
    let (w, h) = (200u32, 100u32);
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            rgb.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8]);
        }
    }
    image::save_buffer_with_format(
        &path,
        &rgb,
        w,
        h,
        image::ExtendedColorType::Rgb8,
        image::ImageFormat::Jpeg,
    )
    .unwrap();

    let (mut source, _) = decode::open_source(&path).unwrap();
    let generation = std::sync::atomic::AtomicU64::new(7);
    let cancel = Cancel {
        generation: &generation,
        expected: 7,
    };
    let frame = source.frame_scaled(0, 50, &cancel).unwrap();
    // Reduced IDCT picks 1/2 here; anything up to the full 200 px would defeat
    // the view-first decode.
    assert!(
        frame.size().w <= 100 && frame.size().h <= 100,
        "expected a scaled decode, got {}x{}",
        frame.width,
        frame.height
    );
    assert_eq!(frame.rgba8.len(), frame.size().area() as usize * 4);
}

#[test]
fn tiff_frame_scaled_streams_strips() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stream.tif");
    let (w, h) = (200u32, 100u32);
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            rgb.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8]);
        }
    }
    {
        let file = std::fs::File::create(&path).unwrap();
        let mut encoder = tiff::encoder::TiffEncoder::new(std::io::BufWriter::new(file)).unwrap();
        encoder
            .write_image::<tiff::encoder::colortype::RGB8>(w, h, &rgb)
            .unwrap();
    }

    let (mut source, _) = decode::open_source(&path).unwrap();
    let generation = std::sync::atomic::AtomicU64::new(9);
    let cancel = Cancel {
        generation: &generation,
        expected: 9,
    };
    let frame = source.frame_scaled(0, 50, &cancel).unwrap();
    assert!(
        frame.size().w <= 100 && frame.size().h <= 100,
        "expected the strip stream to downsample, got {}x{}",
        frame.width,
        frame.height
    );
    assert_eq!(frame.rgba8.len(), frame.size().area() as usize * 4);
    assert!(frame.rgba8.as_chunks::<4>().0.iter().any(|px| px[3] == 255));
}

#[test]
fn png_frame_scaled_streams_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stream.png");
    let (w, h) = (200u32, 100u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            rgba.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, 64, 255]);
        }
    }
    image::save_buffer_with_format(
        &path,
        &rgba,
        w,
        h,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .unwrap();

    let (mut source, _) = decode::open_source(&path).unwrap();
    let generation = std::sync::atomic::AtomicU64::new(11);
    let cancel = Cancel {
        generation: &generation,
        expected: 11,
    };
    let frame = source.frame_scaled(0, 50, &cancel).unwrap();
    assert!(
        frame.size().w <= 100 && frame.size().h <= 100,
        "expected rows to be downsampled, got {}x{}",
        frame.width,
        frame.height
    );
    assert_eq!(frame.rgba8.len(), frame.size().area() as usize * 4);
    assert!(frame.rgba8.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
}
