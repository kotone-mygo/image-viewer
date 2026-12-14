//! Engine lane, thumbnail cache and Save As integration tests.

use image::GenericImageView;
#[allow(unused_imports)]
use std::path::Path;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use image_viewer::app::Engine;
use image_viewer::core::{
    DecodeQuality, Edit, EncodeOptions, Event, Format, Generation, Orientation, Rect, SaveRequest,
    Size, ThumbKey, ViewRequest,
};
use image_viewer::decode;
use image_viewer::settings::Paths;

fn paths_for(dir: &Path) -> Paths {
    Paths::test(dir)
}

fn wait_for<F>(engine: &Engine, mut predicate: F, what: &str) -> Event
where
    F: FnMut(&Event) -> bool,
{
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        for event in engine.poll() {
            if predicate(&event) {
                return event;
            }
        }
        if Instant::now() > deadline {
            panic!("timed out waiting for {what}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn open(engine: &Engine, path: &Path) -> (Generation, image_viewer::core::SourceMeta) {
    let gen = engine.open(path.to_path_buf());
    match wait_for(engine, |e| matches!(e, Event::Opened { .. }), "Opened") {
        Event::Opened { gen: got, meta } => {
            assert_eq!(got, gen);
            (gen, meta)
        }
        _ => unreachable!(),
    }
}

fn write_pixels(path: &Path) {
    // 4×2 row-major distinct colours.
    let mut pixels = Vec::new();
    for y in 0..2u32 {
        for x in 0..4u32 {
            pixels.extend_from_slice(&[(x * 60) as u8, (y * 120 + 10) as u8, 200, 255]);
        }
    }
    image::save_buffer_with_format(
        path,
        &pixels,
        4,
        2,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .unwrap();
}

#[test]
fn fit_and_tile_requests_return_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(paths_for(dir.path()));
    let src = dir.path().join("a.png");
    write_pixels(&src);
    let (gen, meta) = open(&engine, &src);
    assert_eq!(meta.size, Size::new(4, 2));

    engine.request_view(
        gen,
        ViewRequest::Decode {
            target: Size::new(2, 1),
            quality: image_viewer::core::DecodeQuality::Full,
        },
    );
    let display = wait_for(
        &engine,
        |e| matches!(e, Event::DisplayReady { .. }),
        "DisplayReady",
    );
    match display {
        Event::DisplayReady {
            gen: g,
            pixels,
            size,
        } => {
            assert_eq!(g, gen);
            assert_eq!(size, Size::new(2, 1));
            assert_eq!(pixels.len(), 2 * 4);
        }
        _ => unreachable!(),
    }

    engine.request_view(
        gen,
        ViewRequest::Tiles {
            rect: Rect::full(Size::new(4, 2)),
            scale: 1.0,
        },
    );
    let tile = wait_for(
        &engine,
        |e| matches!(e, Event::TileReady { .. }),
        "TileReady",
    );
    match tile {
        Event::TileReady { key, pixels, .. } => {
            assert_eq!(key.x, 0);
            assert_eq!(key.y, 0);
            assert_eq!(pixels.len(), 4 * 2 * 4);
        }
        _ => unreachable!(),
    }
}

#[test]
fn save_rotates_and_crops_pixels_and_size() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(paths_for(dir.path()));
    let src = dir.path().join("a.png");
    write_pixels(&src);
    let (gen, _) = open(&engine, &src);
    engine.set_edits(
        gen,
        vec![Edit::Rotate(1), Edit::Crop(Rect::new(0, 0, 1, 2))],
    );
    let target = dir.path().join("out.png");
    engine.save(
        gen,
        SaveRequest {
            target: target.clone(),
            encode: EncodeOptions::Png,
        },
    );
    wait_for(&engine, |e| matches!(e, Event::Saved { .. }), "Saved");
    let image = image::open(&target).unwrap().to_rgba8();
    assert_eq!(image.dimensions(), (1, 2));
    // After CW rotation the first column is the source bottom row; cropping
    // the left column takes the first pixel of the rotated image.
    let source = image::open(&src).unwrap().to_rgba8();
    assert_eq!(image.get_pixel(0, 0), source.get_pixel(0, 1));
    assert_eq!(image.get_pixel(0, 1), source.get_pixel(1, 1));
}

#[test]
fn save_preserves_mode_and_icc_and_normalizes_exif() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(paths_for(dir.path()));
    let src = dir.path().join("a.jpg");
    // 4×2 JPEG with EXIF Orientaton 6, PixelX/Y, and an ICC profile.
    let mut pixels = Vec::new();
    for y in 0..2u32 {
        for x in 0..4u32 {
            pixels.extend_from_slice(&[(x * 60) as u8, (y * 120 + 10) as u8, 200]);
        }
    }
    image::save_buffer_with_format(
        &src,
        &pixels,
        4,
        2,
        image::ExtendedColorType::Rgb8,
        image::ImageFormat::Jpeg,
    )
    .unwrap();
    let exif = exif_block(4, 2, 6);
    let icc = vec![0x11u8; 128];
    {
        let bytes = std::fs::read(&src).unwrap();
        let mut jpeg = img_parts::jpeg::Jpeg::from_bytes(img_parts::Bytes::from(bytes)).unwrap();
        use img_parts::{ImageEXIF, ImageICC};
        jpeg.set_exif(Some(img_parts::Bytes::from(exif)));
        jpeg.set_icc_profile(Some(img_parts::Bytes::from(icc.clone())));
        std::fs::write(&src, jpeg.encoder().bytes()).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o640)).unwrap();
    }
    let (gen, meta) = open(&engine, &src);
    assert_eq!(meta.orientation, image_viewer::core::Orientation::Rotate90);
    let target = dir.path().join("edited.jpg");
    engine.save(
        gen,
        SaveRequest {
            target: target.clone(),
            encode: EncodeOptions::Jpeg,
        },
    );
    wait_for(&engine, |e| matches!(e, Event::Saved { .. }), "Saved");
    let out = std::fs::read(&target).unwrap();
    let jpeg = img_parts::jpeg::Jpeg::from_bytes(img_parts::Bytes::from(out)).unwrap();
    use img_parts::{ImageEXIF, ImageICC};
    let saved_icc = jpeg.icc_profile().unwrap();
    assert_eq!(saved_icc.as_ref(), icc.as_slice());
    let saved_exif = jpeg.exif().unwrap();
    let parsed = exif::Reader::new()
        .read_raw(saved_exif.to_vec())
        .expect("saved EXIF parses");
    let orientation = parsed
        .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|f| f.value.get_uint(0));
    assert_eq!(orientation, Some(1), "orientation is baked to 1");
    let mut width = None;
    let mut height = None;
    for field in parsed.fields() {
        if field.tag == exif::Tag::PixelXDimension {
            width = field.value.get_uint(0);
        }
        if field.tag == exif::Tag::PixelYDimension {
            height = field.value.get_uint(0);
        }
    }
    assert_eq!((width, height), (Some(2), Some(4)));
    let decoded = image::open(&target).unwrap();
    assert_eq!(decoded.dimensions(), (2, 4));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
    }
}

#[test]
fn save_png_writes_exif_and_icc_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(paths_for(dir.path()));
    let src = dir.path().join("meta.png");
    // 4×2 source with an eXIf block (orientation 1, dims 4×2) and an iCCP.
    let mut pixels = Vec::new();
    for y in 0..2u32 {
        for x in 0..4u32 {
            pixels.extend_from_slice(&[(x * 60) as u8, (y * 120 + 10) as u8, 200, 255]);
        }
    }
    image::save_buffer_with_format(
        &src,
        &pixels,
        4,
        2,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .unwrap();
    let icc = vec![0x22u8; 96];
    {
        let bytes = std::fs::read(&src).unwrap();
        let mut png = img_parts::png::Png::from_bytes(img_parts::Bytes::from(bytes)).unwrap();
        use img_parts::{ImageEXIF, ImageICC};
        png.set_exif(Some(img_parts::Bytes::from(exif_block(4, 2, 1))));
        png.set_icc_profile(Some(img_parts::Bytes::from(icc.clone())));
        std::fs::write(&src, png.encoder().bytes()).unwrap();
    }
    let (gen, _) = open(&engine, &src);
    engine.set_edits(gen, vec![Edit::Rotate(1)]);
    let target = dir.path().join("meta-out.png");
    engine.save(
        gen,
        SaveRequest {
            target: target.clone(),
            encode: EncodeOptions::Png,
        },
    );
    wait_for(&engine, |e| matches!(e, Event::Saved { .. }), "Saved");
    let bytes = std::fs::read(&target).unwrap();
    let png = img_parts::png::Png::from_bytes(img_parts::Bytes::from(bytes)).unwrap();
    use img_parts::{ImageEXIF, ImageICC};
    let saved_icc = png.icc_profile().unwrap();
    assert_eq!(saved_icc.as_ref(), icc.as_slice());
    let saved_exif = png.exif().unwrap();
    let parsed = exif::Reader::new().read_raw(saved_exif.to_vec()).unwrap();
    let orientation = parsed
        .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|f| f.value.get_uint(0));
    assert_eq!(orientation, Some(1));
    let image = image::open(&target).unwrap();
    assert_eq!(image.dimensions(), (2, 4));
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "no half-written tmp files");
}

#[test]
fn prefetch_decodes_a_neighbour_fit_texture() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(paths_for(dir.path()));
    let a = dir.path().join("a.png");
    let b = dir.path().join("b.png");
    write_pixels(&a);
    write_pixels(&b);
    let (gen, _) = open(&engine, &a);
    assert!(engine.try_prefetch(gen, b, Size::new(8, 8)));
    let event = wait_for(
        &engine,
        |e| matches!(e, Event::PreloadReady { .. }),
        "PreloadReady",
    );
    match event {
        Event::PreloadReady { size, pixels, .. } => {
            assert_eq!(size, Size::new(8, 4));
            assert_eq!(pixels.len(), 8 * 4 * 4);
        }
        _ => unreachable!(),
    }
}

#[test]
fn thumbnail_lane_writes_and_reads_cache() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths_for(dir.path());
    let engine = Engine::new(paths.clone());
    let src = dir.path().join("thumb.png");
    // 400×300 gradient.
    let mut pixels = Vec::new();
    for y in 0..300u32 {
        for x in 0..400u32 {
            pixels.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, 100, 255]);
        }
    }
    image::save_buffer_with_format(
        &src,
        &pixels,
        400,
        300,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .unwrap();
    let (gen, _) = open(&engine, &src);
    let mtime = std::fs::metadata(&src).unwrap().modified().unwrap();
    let key = ThumbKey {
        path: src.clone(),
        px: ThumbKey::PX,
        mtime,
        size: std::fs::metadata(&src).unwrap().len(),
        schema: ThumbKey::SCHEMA,
    };
    engine.request_thumbnail(gen, key.clone());
    let event = wait_for(
        &engine,
        |e| matches!(e, Event::ThumbReady { .. }),
        "ThumbReady",
    );
    match event {
        Event::ThumbReady { pixels, size, .. } => {
            assert_eq!(size, Size::new(256, 192));
            assert_eq!(pixels.len(), 256 * 192 * 4);
        }
        _ => unreachable!(),
    }
    let cache = image_viewer::settings::thumbnail_path(&paths, &key);
    assert!(cache.exists(), "thumbnail cache file is written");
    let cached = image::open(&cache).unwrap();
    assert_eq!(cached.dimensions(), (256, 192));
    // A second request hits the disk cache.
    engine.request_thumbnail(gen, key);
    let event = wait_for(
        &engine,
        |e| matches!(e, Event::ThumbReady { .. }),
        "ThumbReady",
    );
    assert!(matches!(event, Event::ThumbReady { .. }));
}

#[test]
fn open_dir_returns_a_forwarding_scan_sequence() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(paths_for(dir.path()));
    let first = engine.open_dir(dir.path().to_path_buf());
    let second = engine.open_dir(dir.path().to_path_buf());
    assert!(second > first);
}

#[test]
fn scan_filters_and_marks_bad_magic() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(paths_for(dir.path()));
    let src = dir.path().join("a.png");
    write_pixels(&src);
    std::fs::write(dir.path().join("b.jpg"), b"not really a jpeg").unwrap();
    std::fs::write(dir.path().join(".hidden.png"), b"hidden").unwrap();
    std::fs::write(dir.path().join("notes.txt"), b"text").unwrap();
    engine.open_dir(dir.path().to_path_buf());
    let mut entries = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let done = engine.poll().into_iter().any(|event| {
            match event {
                Event::DirScanned { entries: chunk, .. } => {
                    entries.extend(chunk);
                }
                Event::DirScanFinished { .. } => return true,
                _ => {}
            }
            false
        });
        if done {
            break;
        }
        if Instant::now() > deadline {
            panic!("scan timed out");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"a.png"));
    assert!(names.contains(&"b.jpg"));
    assert!(!names.contains(&".hidden.png"));
    assert!(!names.contains(&"notes.txt"));
    // v1.2 scans by extension only; the magic check moves to the open.
    let bad = entries.iter().find(|e| e.name == "b.jpg").unwrap();
    assert_eq!(bad.format, Some(Format::Jpeg));
    let gen = engine.open(dir.path().join("b.jpg"));
    match wait_for(
        &engine,
        |event| matches!(event, Event::Failed { gen: g, .. } if *g == gen),
        "open failure",
    ) {
        Event::Failed { .. } => {}
        _ => unreachable!(),
    }
    let good = entries.iter().find(|e| e.name == "a.png").unwrap();
    assert_eq!(good.format, Some(Format::Png));
}

/// Scratch fixtures are not versioned; tests that need a real file skip
/// instead of failing on a fresh checkout (acceptance §Fixtures).
fn scratch_fixture(rel: &str) -> Option<PathBuf> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(".worktrees/_scratch")
        .join(rel);
    path.is_file().then_some(path)
}

#[test]
fn multipage_tiff_switches_pages_with_per_page_meta() {
    let Some(src) = scratch_fixture("research-tiff/fixtures/vary.tif") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(paths_for(dir.path()));
    let (gen, meta) = open(&engine, &src);
    assert_eq!(meta.frame_count, 3);
    assert!(meta.capabilities.multi_page);
    assert!(!meta.capabilities.editable, "multi-page TIFF is read-only");
    assert_eq!(meta.size, Size::new(64, 64));

    let second = engine.request_page(gen, 1);
    assert!(second > gen, "page change bumps the generation");
    let (page_gen, page_meta) = match wait_for(
        &engine,
        |event| matches!(event, Event::PageChanged { .. }),
        "PageChanged",
    ) {
        Event::PageChanged { gen, meta } => (gen, meta),
        _ => unreachable!(),
    };
    assert_eq!(page_gen, second);
    assert_eq!(page_meta.page, 1);
    assert_eq!(page_meta.size, Size::new(128, 96));
    assert_eq!(page_meta.orientation, Orientation::Rotate90);

    engine.reset_edits(second, page_meta.size, page_meta.orientation);
    engine.request_view(
        second,
        ViewRequest::Decode {
            target: page_meta.size,
            quality: image_viewer::core::DecodeQuality::Full,
        },
    );
    match wait_for(
        &engine,
        |event| matches!(event, Event::DisplayReady { gen, .. } if *gen == second),
        "DisplayReady",
    ) {
        Event::DisplayReady { pixels, size, .. } => {
            assert_eq!(size, Size::new(128, 96));
            assert_eq!(pixels.len(), 128 * 96 * 4);
        }
        _ => unreachable!(),
    }

    let third = engine.request_page(second, 2);
    match wait_for(
        &engine,
        |event| matches!(event, Event::PageChanged { gen, .. } if *gen == third),
        "PageChanged page 2",
    ) {
        Event::PageChanged { meta, .. } => {
            assert_eq!(meta.page, 2);
            assert_eq!(meta.size, Size::new(32, 200));
            assert_eq!(meta.orientation, Orientation::Rotate180);
        }
        _ => unreachable!(),
    }
    assert_eq!(engine.request_page(third, 99), third);
    let failure = wait_for(
        &engine,
        |event| matches!(event, Event::Failed { gen, .. } if *gen == third),
        "out-of-range Failed",
    );
    assert!(matches!(failure, Event::Failed { .. }));
}

#[test]
fn svg_renders_on_demand_at_the_requested_target() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(paths_for(dir.path()));
    let src = dir.path().join("shape.svg");
    std::fs::write(
        &src,
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50" viewBox="0 0 100 50">
<rect width="100" height="50" fill="#c00"/></svg>"##,
    )
    .unwrap();
    let (gen, meta) = open(&engine, &src);
    assert!(meta.capabilities.scalable_render);
    assert!(!meta.capabilities.editable);
    assert_eq!(meta.size, Size::new(100, 50));

    engine.request_view(
        gen,
        ViewRequest::Render {
            target: Size::new(200, 100),
        },
    );
    match wait_for(
        &engine,
        |event| matches!(event, Event::DisplayReady { .. }),
        "SVG DisplayReady",
    ) {
        Event::DisplayReady { size, pixels, .. } => {
            assert_eq!(size, Size::new(200, 100));
            assert_eq!(pixels.len(), 200 * 100 * 4);
            assert!(pixels[0] > 150, "red rect is rendered");
        }
        _ => unreachable!(),
    }

    // A second scale is served by the current+previous scalable cache.
    engine.request_view(
        gen,
        ViewRequest::Render {
            target: Size::new(50, 25),
        },
    );
    match wait_for(
        &engine,
        |event| matches!(event, Event::DisplayReady { .. }),
        "SVG DisplayReady 2",
    ) {
        Event::DisplayReady { size, pixels, .. } => {
            assert_eq!(size, Size::new(50, 25));
            assert_eq!(pixels.len(), 50 * 25 * 4);
        }
        _ => unreachable!(),
    }
    // The previous target comes from the cache without decoding again.
    engine.request_view(
        gen,
        ViewRequest::Render {
            target: Size::new(200, 100),
        },
    );
    match wait_for(
        &engine,
        |event| matches!(event, Event::DisplayReady { .. }),
        "SVG cached DisplayReady",
    ) {
        Event::DisplayReady { size, .. } => assert_eq!(size, Size::new(200, 100)),
        _ => unreachable!(),
    }
}

#[test]
fn scalable_render_above_the_texture_limit_is_tiled() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(paths_for(dir.path()));
    engine.set_max_texture(128);
    let src = dir.path().join("wide.svg");
    std::fs::write(
        &src,
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"><rect width="100" height="50" fill="#0a0"/></svg>"##,
    )
    .unwrap();
    let (gen, _) = open(&engine, &src);
    engine.request_view(
        gen,
        ViewRequest::Render {
            target: Size::new(600, 300),
        },
    );
    let mut keys = std::collections::BTreeSet::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        for event in engine.poll() {
            if let Event::TileReady { gen: g, key, .. } = event {
                assert_eq!(g, gen);
                keys.insert((key.x, key.y));
            }
        }
        if keys.len() == 2 {
            break;
        }
        assert!(Instant::now() < deadline, "tiles timed out: {keys:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(keys.into_iter().collect::<Vec<_>>(), vec![(0, 0), (1, 0)]);
}

#[test]
fn pdf_pages_render_at_96_dpi_and_switch() {
    let Some(src) = scratch_fixture("research-pdf/fixtures/pages12.pdf") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(paths_for(dir.path()));
    let (gen, meta) = open(&engine, &src);
    assert_eq!(meta.format, Format::Pdf);
    assert_eq!(meta.frame_count, 12);
    assert!(meta.capabilities.multi_page);
    assert!(meta.capabilities.scalable_render);
    assert!(!meta.capabilities.editable);
    // A4 at 96 dpi (spec §3.2).
    assert_eq!(meta.size, Size::new(794, 1123));

    engine.request_view(gen, ViewRequest::Render { target: meta.size });
    match wait_for(
        &engine,
        |event| matches!(event, Event::DisplayReady { .. }),
        "PDF DisplayReady",
    ) {
        Event::DisplayReady { size, pixels, .. } => {
            assert_eq!(size, meta.size);
            assert_eq!(pixels.len(), (794 * 1123 * 4) as usize);
        }
        _ => unreachable!(),
    }

    let second = engine.request_page(gen, 2);
    let changed = wait_for(
        &engine,
        |event| matches!(event, Event::PageChanged { gen, .. } if *gen == second),
        "PDF PageChanged",
    );
    let page_meta = match changed {
        Event::PageChanged { meta, .. } => meta,
        _ => unreachable!(),
    };
    assert_eq!(page_meta.page, 2);
    engine.reset_edits(second, page_meta.size, page_meta.orientation);
    engine.request_view(
        second,
        ViewRequest::Render {
            target: page_meta.size,
        },
    );
    match wait_for(
        &engine,
        |event| matches!(event, Event::DisplayReady { gen, .. } if *gen == second),
        "PDF DisplayReady page 2",
    ) {
        Event::DisplayReady { size, .. } => assert_eq!(size, page_meta.size),
        _ => unreachable!(),
    }

    // Encrypted PDF: the open fails with Unsupported and no image is shown.
    if let Some(encrypted) = scratch_fixture("research-pdf/fixtures/enc_aes256.pdf") {
        let failed_gen = engine.open(encrypted);
        let event = wait_for(
            &engine,
            |event| matches!(event, Event::Failed { gen, .. } if *gen == failed_gen),
            "encrypted PDF Failed",
        );
        match event {
            Event::Failed { error, .. } => {
                assert!(matches!(
                    error,
                    image_viewer::core::ViewerError::Unsupported { .. }
                ));
            }
            _ => unreachable!(),
        }
    }
}

fn exif_block(width: u32, height: u32, orientation: u16) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"II*\0");
    buf.extend_from_slice(&8u32.to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes()); // IFD0 entries
    buf.extend_from_slice(&0x0112u16.to_le_bytes());
    buf.extend_from_slice(&3u16.to_le_bytes());
    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend_from_slice(&orientation.to_le_bytes());
    buf.extend_from_slice(&[0, 0]);
    buf.extend_from_slice(&0x8769u16.to_le_bytes());
    buf.extend_from_slice(&4u16.to_le_bytes());
    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend_from_slice(&38u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes());
    buf.extend_from_slice(&0xA002u16.to_le_bytes());
    buf.extend_from_slice(&4u16.to_le_bytes());
    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend_from_slice(&width.to_le_bytes());
    buf.extend_from_slice(&0xA003u16.to_le_bytes());
    buf.extend_from_slice(&4u16.to_le_bytes());
    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend_from_slice(&height.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf
}

#[allow(dead_code)]
fn frame_count(path: &Path) -> u32 {
    let (source, _) = decode::open_source(path).unwrap();
    source.meta().frame_count
}

#[allow(dead_code)]
fn unused(_: PathBuf) {}

#[test]
fn open_defers_pixels_until_a_view_is_requested() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(paths_for(dir.path()));
    let src = dir.path().join("a.png");
    write_pixels(&src);
    let (gen, meta) = open(&engine, &src);
    assert_eq!(meta.size, Size::new(4, 2));

    // v1.2 opens for metadata only; a texture only arrives once the UI asks
    // for a view size (ADR-0009).
    let deadline = Instant::now() + Duration::from_millis(200);
    while Instant::now() < deadline {
        for event in engine.poll() {
            assert!(
                !matches!(event, Event::DisplayReady { .. }),
                "opening must not decode display pixels"
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    engine.request_view(
        gen,
        ViewRequest::Decode {
            target: Size::new(2, 1),
            quality: DecodeQuality::Full,
        },
    );
    match wait_for(
        &engine,
        |event| matches!(event, Event::DisplayReady { gen: g, .. } if *g == gen),
        "DisplayReady",
    ) {
        Event::DisplayReady { pixels, size, .. } => {
            assert_eq!(size, Size::new(2, 1));
            assert_eq!(pixels.len(), 2 * 4);
        }
        _ => unreachable!(),
    }
}

#[test]
fn prefetch_then_open_neighbour_displays() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(paths_for(dir.path()));
    let a = dir.path().join("a.png");
    let b = dir.path().join("b.png");
    write_pixels(&a);
    write_pixels(&b);
    let (gen, _) = open(&engine, &a);
    assert!(engine.try_prefetch(gen, b.clone(), Size::new(4, 2)));
    wait_for(
        &engine,
        |event| matches!(event, Event::PreloadReady { .. }),
        "PreloadReady",
    );

    let (gen_b, _) = open(&engine, &b);
    engine.request_view(
        gen_b,
        ViewRequest::Decode {
            target: Size::new(4, 2),
            quality: DecodeQuality::Full,
        },
    );
    match wait_for(
        &engine,
        |event| matches!(event, Event::DisplayReady { gen, .. } if *gen == gen_b),
        "DisplayReady",
    ) {
        Event::DisplayReady { size, .. } => assert_eq!(size, Size::new(4, 2)),
        _ => unreachable!(),
    }
}
