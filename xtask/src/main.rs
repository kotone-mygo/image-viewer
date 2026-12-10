//! Development tasks: `cargo xtask install|uninstall|bench|gen-fixtures|windows`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use image_viewer::core::{Affine, Size};
use image_viewer::render;

const MIMES: &[&str] = &[
    "image/jpeg",
    "image/png",
    "image/webp",
    "image/gif",
    "image/bmp",
    "image/tiff",
    "image/x-icon",
    "image/vnd.microsoft.icon",
    "image/qoi",
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("install") => install(),
        Some("uninstall") => uninstall(),
        Some("bench") => bench(),
        Some("windows") => windows(&args[1..]),
        Some("gen-fixtures") | Some("fixtures") => {
            let dir = args
                .get(1)
                .map(PathBuf::from)
                .unwrap_or_else(|| scratch_dir().join("fixtures"));
            let all = args.iter().any(|a| a == "--all");
            gen_fixtures(&dir, all)
        }
        _ => {
            eprintln!(
                "用法：cargo xtask <install|uninstall|bench|gen-fixtures [DIR] [--all]|windows [--debug] [--no-copy] [--run] [--out DIR]>"
            );
            std::process::exit(2);
        }
    };
    if let Err(error) = result {
        eprintln!("xtask: {error}");
        std::process::exit(1);
    }
}

type DynResult = Result<(), Box<dyn std::error::Error>>;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn scratch_dir() -> PathBuf {
    repo_root().join(".worktrees/_scratch")
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn xdg_dir(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| home().join(fallback))
}

// ------------------------------------------------------------------ install

fn install() -> DynResult {
    let root = repo_root();
    println!("building release binary…");
    let status = Command::new("cargo")
        .args(["build", "--release", "--bin", "image-viewer"])
        .current_dir(&root)
        .status()?;
    if !status.success() {
        return Err("cargo build --release failed".into());
    }
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let binary = target.join("release/image-viewer");
    if !binary.exists() {
        return Err(format!("release binary not found at {}", binary.display()).into());
    }

    let bin_dir = home().join(".local/bin");
    let apps_dir = xdg_dir("XDG_DATA_HOME", ".local/share").join("applications");
    let icon_dir = xdg_dir("XDG_DATA_HOME", ".local/share").join("icons/hicolor/scalable/apps");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&apps_dir)?;
    std::fs::create_dir_all(&icon_dir)?;

    let installed_bin = bin_dir.join("image-viewer");
    std::fs::copy(&binary, &installed_bin)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&installed_bin, std::fs::Permissions::from_mode(0o755))?;
    }

    let icon_src = root.join("packaging/icons/image-viewer.svg");
    let icon_dst = icon_dir.join("image-viewer.svg");
    std::fs::copy(&icon_src, &icon_dst)?;

    let template = std::fs::read_to_string(root.join("packaging/image-viewer.desktop"))?;
    let exec = desktop_quote(&installed_bin);
    let desktop = template.replace(
        "Exec=image-viewer %f",
        &format!("Exec={exec} %f\nTryExec={exec}"),
    );
    let desktop_path = apps_dir.join("image-viewer.desktop");
    std::fs::write(&desktop_path, desktop)?;

    if Command::new("update-desktop-database")
        .arg(&apps_dir)
        .status()
        .is_err()
    {
        println!("note: update-desktop-database not found");
    }

    let mut configured = 0;
    for mime in MIMES {
        if set_default_mime(mime) {
            configured += 1;
        } else {
            println!("note: run `gio mime {mime} image-viewer.desktop`");
        }
    }
    println!(
        "installed {} ({} MIME types configured)",
        installed_bin.display(),
        configured
    );
    println!("desktop: {}", desktop_path.display());
    println!("icon:    {}", icon_dst.display());
    Ok(())
}

fn set_default_mime(mime: &str) -> bool {
    let gio = Command::new("gio")
        .args(["mime", mime, "image-viewer.desktop"])
        .status();
    match gio {
        Ok(status) if status.success() => return true,
        Ok(_) | Err(_) => {}
    }
    match Command::new("xdg-mime")
        .args(["default", "image-viewer.desktop", mime])
        .status()
    {
        Ok(status) if status.success() => true,
        _ => false,
    }
}

fn desktop_quote(path: &Path) -> String {
    let text = path.display().to_string();
    if text.contains(' ') || text.contains('"') {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        text
    }
}

fn uninstall() -> DynResult {
    let bin = home().join(".local/bin/image-viewer");
    let apps_dir = xdg_dir("XDG_DATA_HOME", ".local/share").join("applications");
    let desktop = apps_dir.join("image-viewer.desktop");
    let icon = xdg_dir("XDG_DATA_HOME", ".local/share")
        .join("icons/hicolor/scalable/apps/image-viewer.svg");
    for path in [&bin, &desktop, &icon] {
        if path.exists() {
            std::fs::remove_file(path)?;
            println!("removed {}", path.display());
        } else {
            println!("missing {}", path.display());
        }
    }
    let _ = Command::new("update-desktop-database")
        .arg(&apps_dir)
        .status();
    println!("config.toml / state.toml / thumbnail cache were kept.");
    Ok(())
}

// ------------------------------------------------------------------ fixtures

fn gen_fixtures(dir: &Path, all: bool) -> DynResult {
    std::fs::create_dir_all(dir)?;
    println!("writing fixtures to {}", dir.display());

    save_png(&dir.join("gradient-8mp.png"), 3266, 2449)?;
    save_jpeg(&dir.join("photo-24mp.jpg"), 6000, 4000)?;
    save_png(&dir.join("transparent.png"), 1200, 900)?;
    save_small_png(&dir.join("small-4x2.png"))?;
    save_png16(&dir.join("sixteen-bit.png"))?;
    save_tiff(&dir.join("small.tiff"))?;
    save_oriented_jpeg(&dir.join("oriented-6.jpg"))?;
    save_truncated(&dir.join("truncated.png"))?;
    std::fs::write(dir.join("future.jxl"), [0xFF, 0x0A, 0x00, 0x00])?;
    std::fs::write(dir.join("bad-magic.jpg"), b"not a jpeg")?;
    save_gif(&dir.join("anim.gif"))?;
    save_apng(&dir.join("anim.png"))?;
    save_animated_webp(&dir.join("anim.webp"))?;
    save_too_big_header(&dir.join("too-big.png"))?;

    if all {
        println!("generating 100 MP PNG (this takes a while)…");
        save_png(&dir.join("gradient-100mp.png"), 10_000, 10_000)?;
    }
    println!("done.");
    Ok(())
}

fn gradient(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        for x in 0..width {
            out.extend_from_slice(&[
                ((x * 255) / width.max(1)) as u8,
                ((y * 255) / height.max(1)) as u8,
                (((x + y) / 8) % 256) as u8,
                255,
            ]);
        }
    }
    out
}

fn save_png(path: &Path, width: u32, height: u32) -> DynResult {
    let pixels = gradient(width, height);
    image::save_buffer_with_format(
        path,
        &pixels,
        width,
        height,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )?;
    Ok(())
}

fn save_jpeg(path: &Path, width: u32, height: u32) -> DynResult {
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 3);
    for y in 0..height {
        for x in 0..width {
            pixels.extend_from_slice(&[
                ((x * 255) / width.max(1)) as u8,
                ((y * 255) / height.max(1)) as u8,
                128,
            ]);
        }
    }
    image::save_buffer_with_format(
        path,
        &pixels,
        width,
        height,
        image::ExtendedColorType::Rgb8,
        image::ImageFormat::Jpeg,
    )?;
    Ok(())
}

fn save_small_png(path: &Path) -> DynResult {
    let pixels = [
        255u8, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
    ];
    image::save_buffer_with_format(
        path,
        &pixels,
        2,
        2,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )?;
    Ok(())
}

fn save_png16(path: &Path) -> DynResult {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 2, 2);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header()?;
        let pixels = [
            65535u16, 0, 0, 0, 65535, 0, 0, 0, 65535, 65535, 65535, 65535,
        ];
        let mut raw = Vec::new();
        for value in pixels {
            raw.extend_from_slice(&value.to_be_bytes());
        }
        writer.write_image_data(&raw)?;
        writer.finish()?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

fn save_tiff(path: &Path) -> DynResult {
    let pixels = [
        255u8, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
    ];
    image::save_buffer_with_format(
        path,
        &pixels,
        2,
        2,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Tiff,
    )?;
    Ok(())
}

fn save_oriented_jpeg(path: &Path) -> DynResult {
    save_jpeg(path, 8, 4)?;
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
    let bytes = std::fs::read(path)?;
    let mut jpeg = img_parts::jpeg::Jpeg::from_bytes(img_parts::Bytes::from(bytes))?;
    use img_parts::ImageEXIF;
    jpeg.set_exif(Some(img_parts::Bytes::from(exif)));
    std::fs::write(path, jpeg.encoder().bytes())?;
    Ok(())
}

fn save_truncated(path: &Path) -> DynResult {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 2, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&[255u8; 16])?;
        writer.finish()?;
    }
    bytes.truncate(bytes.len() / 2);
    std::fs::write(path, bytes)?;
    Ok(())
}

fn save_too_big_header(path: &Path) -> DynResult {
    // A valid IHDR for 20000×20000 (400 MP) with no image data: the decoder
    // rejects on size before allocating.
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&20_000u32.to_be_bytes());
    ihdr.extend_from_slice(&20_000u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    write_chunk(&mut bytes, b"IHDR", &ihdr);
    // A valid empty zlib stream so read_info() succeeds and our 375 MP gate is
    // the first thing that sees the dimensions.
    write_chunk(
        &mut bytes,
        b"IDAT",
        &[0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
    );
    write_chunk(&mut bytes, b"IEND", &[]);
    std::fs::write(path, bytes)?;
    Ok(())
}

fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    let mut crc_input = Vec::new();
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(payload);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn save_gif(path: &Path) -> DynResult {
    let palette = [0u8, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255];
    let mut bytes = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut bytes, 2, 2, &palette)?;
        encoder.set_repeat(gif::Repeat::Infinite)?;
        for index in 1u8..=3 {
            let frame = gif::Frame {
                width: 2,
                height: 2,
                delay: 20,
                dispose: gif::DisposalMethod::Keep,
                buffer: std::borrow::Cow::Owned(vec![index; 4]),
                ..Default::default()
            };
            encoder.write_frame(&frame)?;
        }
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

fn save_apng(path: &Path) -> DynResult {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 2, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_animated(3, 0)?;
        let mut writer = encoder.write_header()?;
        for (index, color) in [[255u8, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]]
            .iter()
            .enumerate()
        {
            writer.set_frame_delay(2, 20)?;
            writer.write_image_data(&color.repeat(4))?;
            let _ = index;
        }
        writer.finish()?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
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
            .expect("webp encode");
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

fn save_animated_webp(path: &Path) -> DynResult {
    let mut chunks = Vec::new();
    let mut vp8x = vec![0u8; 10];
    vp8x[0] = 0x02;
    vp8x[4] = 1;
    vp8x[7] = 1;
    chunks.extend(riff_chunk(b"VP8X", &vp8x));
    chunks.extend(riff_chunk(b"ANIM", &[0, 0, 0, 0, 0, 0]));
    for color in [[255u8, 0, 0, 255], [0, 255, 0, 255]] {
        let mut payload = Vec::new();
        payload.extend_from_slice(&[0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 10, 0, 0, 0]);
        payload.extend(riff_chunk(b"VP8L", &vp8l_payload(color)));
        chunks.extend(riff_chunk(b"ANMF", &payload));
    }
    let mut riff = Vec::new();
    riff.extend_from_slice(b"RIFF");
    riff.extend_from_slice(&((chunks.len() + 4) as u32).to_le_bytes());
    riff.extend_from_slice(b"WEBP");
    riff.extend_from_slice(&chunks);
    std::fs::write(path, riff)?;
    Ok(())
}

// -------------------------------------------------------- windows test build

const WINDOWS_TARGET: &str = "x86_64-pc-windows-gnu";
const MINGW_STRIP: &str = "x86_64-w64-mingw32-strip";
/// Where the test build lands on the Windows host (ADR-0005).
const WINDOWS_OUT: &str = r"D:\dev\image-viewer";

/// Build the Windows test build and, on WSL, copy it to the Windows host.
///
/// The exe is a **test build**, not a second supported platform: it keeps its
/// state under `D:\temp\image-viewer` and ships no installer (ADR-0005).
fn windows(args: &[String]) -> DynResult {
    let debug = args.iter().any(|a| a == "--debug");
    let run = args.iter().any(|a| a == "--run");
    let no_copy = args.iter().any(|a| a == "--no-copy");
    let out = flag_value(args, "--out").unwrap_or_else(|| WINDOWS_OUT.to_owned());
    let profile = if debug { "debug" } else { "release" };

    if let Ok(output) = Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
    {
        let installed = String::from_utf8_lossy(&output.stdout);
        if !installed.lines().any(|line| line.trim() == WINDOWS_TARGET) {
            return Err(
                format!("缺少 {WINDOWS_TARGET}：先 rustup target add {WINDOWS_TARGET}").into(),
            );
        }
    }
    if !debug {
        Command::new(MINGW_STRIP)
            .arg("--version")
            .output()
            .map_err(|_| format!("找不到 {MINGW_STRIP}：先安裝 binutils-mingw-w64"))?;
    }

    println!("建置 {WINDOWS_TARGET}（{profile}）…");
    let mut build = Command::new(env!("CARGO"));
    build
        .args([
            "build",
            "--package",
            "image-viewer",
            "--target",
            WINDOWS_TARGET,
        ])
        .current_dir(repo_root());
    if !debug {
        build.arg("--release");
    }
    if !build.status()?.success() {
        return Err("cargo build 失敗".into());
    }

    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root().join("target"));
    let exe = target_dir
        .join(WINDOWS_TARGET)
        .join(profile)
        .join("image-viewer.exe");
    if !exe.exists() {
        return Err(format!("找不到 {}", exe.display()).into());
    }
    let before = std::fs::metadata(&exe)?.len();
    if !debug && !Command::new(MINGW_STRIP).arg(&exe).status()?.success() {
        return Err("strip 失敗".into());
    }
    let after = std::fs::metadata(&exe)?.len();
    println!(
        "exe：{}（{:.1} MB{}）",
        exe.display(),
        after as f64 / (1024.0 * 1024.0),
        if debug {
            String::new()
        } else {
            format!("，strip 前 {:.1} MB", before as f64 / (1024.0 * 1024.0))
        }
    );

    if no_copy {
        println!("--no-copy：exe 留在上面的路徑");
        return Ok(());
    }
    let dest = copy_to_windows(&exe, &out)?;
    println!("已放到 {dest}");
    if run {
        Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-Command",
                &format!("Start-Process -FilePath '{dest}'"),
            ])
            .status()?;
        println!("已在 Windows 啟動；狀態留在 D:\\temp\\image-viewer");
    }
    Ok(())
}

/// Copy through the Windows side: `/mnt/c` and `/mnt/d` are read-only mounts
/// inside WSL, so the file travels over the `\\\\wsl.localhost` share instead.
fn copy_to_windows(exe: &Path, out: &str) -> Result<String, Box<dyn std::error::Error>> {
    let unc = Command::new("wslpath")
        .arg("-w")
        .arg(exe)
        .output()
        .map_err(|_| "找不到 wslpath：這不是 WSL，改用 --no-copy 自己複製")?;
    if !unc.status.success() {
        return Err("wslpath -w 失敗：這不是 WSL，改用 --no-copy 自己複製".into());
    }
    let unc = String::from_utf8(unc.stdout)?.trim().to_owned();
    let dest = format!("{out}\\image-viewer.exe");
    let script = format!(
        "New-Item -ItemType Directory -Force -Path '{out}' | Out-Null; \
         Copy-Item -LiteralPath '{unc}' -Destination '{dest}' -Force; \
         if (Test-Path -LiteralPath '{dest}') {{ 'copied' }} else {{ 'missing' }}"
    );
    let copied = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .map_err(|_| "找不到 powershell.exe：這不是 WSL，改用 --no-copy 自己複製")?;
    let stdout = String::from_utf8_lossy(&copied.stdout);
    if !stdout.contains("copied") {
        return Err(format!("複製到 {dest} 失敗：{}", stdout.trim()).into());
    }
    Ok(dest)
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|arg| arg == flag)
        .and_then(|index| args.get(index + 1))
        .cloned()
}

// ------------------------------------------------------------------ bench

fn bench() -> DynResult {
    println!("# image-viewer bench\n");
    println!("- date (unix): {}", unix_time());
    println!("- os: {}", std::env::consts::OS);
    println!("- arch: {}", std::env::consts::ARCH);
    println!(
        "- session: {}",
        std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into())
    );
    println!("- adapter texture limit: 8192 (eframe default; CPU-only bench)");
    // `/proc` is a Linux interface. A Windows process started from a WSL
    // directory resolves `/proc/...` through the `\\wsl.localhost` share and
    // would report WSL's CPU and memory as if they were the host's.
    if cfg!(unix) {
        if let Some(cpu) = cpu_model() {
            println!("- cpu: {cpu}");
        }
        if let Some(ram) = mem_total() {
            println!("- ram: {} GiB", ram / 1024 / 1024);
        }
    }
    println!("\n| case | pixels | fit ms | tile ms | thumb ms |");
    println!("| --- | --- | --- | --- | --- |");
    let mut pan_level0: Option<std::sync::Arc<render::Level>> = None;
    for (label, width, height) in [
        ("8 MP", 3266u32, 2449u32),
        ("24 MP", 6000, 4000),
        ("100 MP", 10_000, 10_000),
    ] {
        let pixels = gradient(width, height);
        let size = Size::new(width, height);
        let level0 = std::sync::Arc::new(render::Level::new(0, size, std::sync::Arc::new(pixels)));
        if label == "100 MP" {
            pan_level0 = Some(level0.clone());
        }
        let target = render::select_level(size, Size::new(1920, 1080), render::max_level(size));
        let start = Instant::now();
        let mut pyramid = render::Pyramid::new(level0.clone(), render::DECODED_BUDGET);
        let level = pyramid.get_or_build(target).expect("level");
        let fit_ms = start.elapsed().as_secs_f64() * 1000.0;

        let start = Instant::now();
        render::fit_pixels(&level, size, Affine::IDENTITY, Size::new(1920, 1080)).expect("fit");
        let render_ms = start.elapsed().as_secs_f64() * 1000.0;

        let start = Instant::now();
        let _ = render::tile_pixels(
            &level0,
            size,
            Affine::IDENTITY,
            image_viewer::core::TileKey {
                level: 0,
                x: 0,
                y: 0,
            },
            false,
        );
        let tile_ms = start.elapsed().as_secs_f64() * 1000.0;

        let start = Instant::now();
        let _ = render::thumbnail_rgba(&level0.data, size, 256).expect("thumb");
        let thumb_ms = start.elapsed().as_secs_f64() * 1000.0;

        println!(
            "| {label} | {} | {:.1} | {:.1} | {:.1} |",
            size.area(),
            fit_ms + render_ms,
            tile_ms,
            thumb_ms
        );
    }
    if let Some(level0) = pan_level0 {
        let size = level0.size;
        let viewport = Size::new(1920, 1080);
        let frames = 30u32;
        let mut max_upload = 0usize;
        let mut tile_count = 0usize;
        let start = Instant::now();
        for i in 0..frames {
            let max_x = size.w.saturating_sub(viewport.w);
            let max_y = size.h.saturating_sub(viewport.h);
            let x = (i * 37) % max_x.max(1);
            let y = (i * 53) % max_y.max(1);
            let rect =
                image_viewer::core::Rect::new(x, y, viewport.w.min(size.w), viewport.h.min(size.h));
            let keys = render::visible_tile_keys(size, 0, rect);
            tile_count = tile_count.max(keys.len());
            for key in keys {
                let (pixels, _) = render::tile_pixels(&level0, size, Affine::IDENTITY, key, true);
                max_upload = max_upload.max(pixels.len());
            }
        }
        let elapsed = start.elapsed().as_secs_f64();
        println!("\n### Actual Size pan (100 MP, 1920x1080, 30 frames)");
        println!(
            "- {:.1} fps CPU render; {:.2} ms/frame; {} tile(s)/frame; max single tile {:.2} MB",
            frames as f64 / elapsed,
            elapsed * 1000.0 / frames as f64,
            tile_count,
            max_upload as f64 / (1024.0 * 1024.0)
        );
    }

    let anim_size = Size::new(512, 512);
    let anim_level = std::sync::Arc::new(render::Level::new(
        0,
        anim_size,
        std::sync::Arc::new(gradient(anim_size.w, anim_size.h)),
    ));
    let anim_frames = 60u32;
    let start = Instant::now();
    for _ in 0..anim_frames {
        render::fit_pixels(&anim_level, anim_size, Affine::IDENTITY, anim_size).expect("frame");
    }
    let elapsed = start.elapsed().as_secs_f64();
    println!("\n### Animation (512x512 fit, 60 frames)");
    println!(
        "- {:.2} ms/frame CPU render (~{:.0} fps); UI clock pacing is not measured here",
        elapsed * 1000.0 / anim_frames as f64,
        anim_frames as f64 / elapsed
    );
    println!("\n> WSLg/software rasterizer numbers are a regression baseline, not a release gate (§4.5).");
    Ok(())
}

fn unix_time() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cpu_model() -> Option<String> {
    let text = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    text.lines()
        .find(|line| line.starts_with("model name"))
        .and_then(|line| line.split_once(':'))
        .map(|(_, value)| value.trim().to_owned())
}

fn mem_total() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    text.lines()
        .find(|line| line.starts_with("MemTotal:"))
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse::<u64>().ok())
}
