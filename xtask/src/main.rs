//! Development tasks: `cargo xtask install|uninstall|bench|gen-fixtures|windows|shot`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use image_viewer::core::{Affine, DecodeQuality, Format, RenderRequest, Size};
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
    "image/jxl",
    "image/avif",
    "image/vnd.adobe.photoshop",
    "image/svg+xml",
    "application/pdf",
    "image/x-dcraw",
];

/// Only these become the desktop's default handler; PDF / SVG / RAW are
/// registered as handlers without taking over the default (spec §2.4).
const DEFAULT_MIMES: &[&str] = &[
    "image/jpeg",
    "image/png",
    "image/webp",
    "image/gif",
    "image/bmp",
    "image/tiff",
    "image/x-icon",
    "image/vnd.microsoft.icon",
    "image/qoi",
    "image/jxl",
    "image/avif",
    "image/vnd.adobe.photoshop",
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("install") => install(),
        Some("uninstall") => uninstall(),
        Some("bench") => bench(),
        Some("windows") => windows_test_build(&args[1..]),
        Some("shot") => shot(&args[1..]),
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
                "用法：cargo xtask <install|uninstall|bench|gen-fixtures [DIR] [--all]|windows [--no-copy] [--out DIR] [--bench]|shot [--view V] [--image PATH] [--config FILE] [--crop x,y,w,h] [--out DIR] [--name N] [--dump-layout]>"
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
    for mime in DEFAULT_MIMES {
        if set_default_mime(mime) {
            configured += 1;
        } else {
            println!("note: run `gio mime {mime} image-viewer.desktop`");
        }
    }
    println!(
        "installed {} ({} default MIME types, {} handler-only)",
        installed_bin.display(),
        configured,
        MIMES.len() - DEFAULT_MIMES.len()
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
    matches!(
        Command::new("xdg-mime")
            .args(["default", "image-viewer.desktop", mime])
            .status(),
        Ok(status) if status.success()
    )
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
fn windows_test_build(args: &[String]) -> DynResult {
    let no_copy = args.iter().any(|a| a == "--no-copy");
    let bench = args.iter().any(|a| a == "--bench");
    let out = flag_value(args, "--out").unwrap_or_else(|| WINDOWS_OUT.to_owned());
    if bench && no_copy {
        return Err("--bench 要拿掉 --no-copy：bench 在 Windows 上跑".into());
    }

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
    Command::new(MINGW_STRIP)
        .arg("--version")
        .output()
        .map_err(|_| format!("找不到 {MINGW_STRIP}：先安裝 binutils-mingw-w64"))?;

    println!("建置 {WINDOWS_TARGET}（release）…");
    let build = Command::new(env!("CARGO"))
        .args([
            "build",
            "--release",
            "--package",
            "image-viewer",
            "--target",
            WINDOWS_TARGET,
        ])
        .current_dir(repo_root())
        .status()?;
    if !build.success() {
        return Err("cargo build 失敗".into());
    }

    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root().join("target"));
    let exe = target_dir
        .join(WINDOWS_TARGET)
        .join("release")
        .join("image-viewer.exe");
    if !exe.exists() {
        return Err(format!("找不到 {}", exe.display()).into());
    }
    let before = std::fs::metadata(&exe)?.len();
    if !Command::new(MINGW_STRIP).arg(&exe).status()?.success() {
        return Err("strip 失敗".into());
    }
    let after = std::fs::metadata(&exe)?.len();
    println!(
        "exe：{}（strip {:.1} → {:.1} MB）",
        exe.display(),
        before as f64 / (1024.0 * 1024.0),
        after as f64 / (1024.0 * 1024.0),
    );

    if no_copy {
        println!("--no-copy：exe 留在上面的路徑");
        return Ok(());
    }
    let dest = copy_to_windows(&exe, &out, "image-viewer.exe")?;
    println!("已放到 {dest}");
    if bench {
        windows_bench(&target_dir, &out)?;
    }
    Ok(())
}

/// `--bench`: ship `xtask.exe` and run the CPU bench on the Windows side.
fn windows_bench(target_dir: &Path, out: &str) -> DynResult {
    println!("建置 xtask（{WINDOWS_TARGET}, release）…");
    let build = Command::new(env!("CARGO"))
        .args([
            "build",
            "--release",
            "--package",
            "xtask",
            "--target",
            WINDOWS_TARGET,
        ])
        .current_dir(repo_root())
        .status()?;
    if !build.success() {
        return Err("cargo build --package xtask 失敗".into());
    }
    let xtask = target_dir
        .join(WINDOWS_TARGET)
        .join("release")
        .join("xtask.exe");
    if !xtask.is_file() {
        return Err(format!("找不到 {}", xtask.display()).into());
    }
    let dest = copy_to_windows(&xtask, out, "xtask.exe")?;
    println!("已放到 {dest}");
    // Set-Location matters: from a WSL directory a `/proc/…` path resolves to
    // WSL's /proc through the 9p share, which prints the wrong RAM. bench is
    // CPU-only, so `cpu`/`ram` stay absent on Windows (docs/agents/environment.md).
    let report = format!(r"{out}\bench-windows.md");
    let script = format!(
        "[Console]::OutputEncoding=[Text.Encoding]::UTF8; \
         Set-Location '{out}'; \
         & '.\\xtask.exe' bench | Out-File -Encoding utf8 '{report}'; \
         'exit=' + $LASTEXITCODE"
    );
    let run = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()?;
    let stdout = String::from_utf8_lossy(&run.stdout).replace('\r', "");
    println!("{}", stdout.trim());
    if !stdout.contains("exit=0") {
        return Err(format!("Windows 上的 xtask bench 失敗（{}）", stdout.trim()).into());
    }
    let wsl = Command::new("wslpath").arg("-u").arg(&report).output()?;
    if !wsl.status.success() {
        return Err("wslpath -u 失敗".into());
    }
    let path = String::from_utf8_lossy(&wsl.stdout).trim().to_owned();
    println!("報告：{path}");
    match std::fs::read_to_string(&path) {
        Ok(text) => print!("{}", text.trim_start_matches('\u{feff}')),
        Err(error) => println!("（讀不到報告：{error}）"),
    }
    Ok(())
}

/// Copy through the Windows side: `/mnt/c` and `/mnt/d` are read-only mounts
/// inside WSL, so the file travels over the `\\\\wsl.localhost` share instead.
fn copy_to_windows(
    file: &Path,
    out: &str,
    name: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let unc = Command::new("wslpath")
        .arg("-w")
        .arg(file)
        .output()
        .map_err(|_| "找不到 wslpath：這不是 WSL，改用 --no-copy 自己複製")?;
    if !unc.status.success() {
        return Err("wslpath -w 失敗：這不是 WSL，改用 --no-copy 自己複製".into());
    }
    let unc = String::from_utf8(unc.stdout)?.trim().to_owned();
    let dest = format!(r"{out}\{name}");
    let script = format!(
        "New-Item -ItemType Directory -Force -Path '{out}' | Out-Null; \
         Copy-Item -LiteralPath '{unc}' -Destination '{dest}' -Force; \
         $src = (Get-Item -LiteralPath '{unc}').Length; \
         $dst = (Get-Item -LiteralPath '{dest}').Length; \
         if ($src -eq $dst) {{ 'copied ' + $dst }} else {{ 'mismatch ' + $dst + ' of ' + $src }}"
    );
    let copied = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .map_err(|_| "找不到 powershell.exe：這不是 WSL，改用 --no-copy 自己複製")?;
    let stdout = String::from_utf8_lossy(&copied.stdout);
    if !stdout.contains("copied") {
        return Err(format!(
            "複製到 {dest} 失敗（{}）：Windows 上正在執行這個 exe 時檔案會被鎖住，先關掉再跑",
            stdout.trim()
        )
        .into());
    }
    Ok(dest)
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|arg| arg == flag)
        .and_then(|index| args.get(index + 1))
        .cloned()
}

// ------------------------------------------------------------------- shot

const SHOT_VIEWS: &[&str] = &["fit", "actual", "zoom2", "crop", "settings", "help"];
const SHOT_TIMEOUT_SECS: u32 = 60;

/// `cargo xtask shot`: screenshot the debug build's viewport to a PNG.
fn shot(args: &[String]) -> DynResult {
    let view = flag_value(args, "--view").unwrap_or_else(|| "fit".to_owned());
    if !SHOT_VIEWS.contains(&view.as_str()) {
        return Err(format!("未知 --view {view}；可用 {}", SHOT_VIEWS.join(" / ")).into());
    }
    let crop = flag_value(args, "--crop");
    let dump = args.iter().any(|arg| arg == "--dump-layout");
    let image = flag_value(args, "--image").map(PathBuf::from);
    if let Some(path) = &image {
        if !path.exists() {
            return Err(format!("找不到影像 {}", path.display()).into());
        }
    }
    if let Some(rect) = &crop {
        if view != "crop" {
            return Err("--crop 只在 --view crop 下有意義".into());
        }
        if parse_crop(rect).is_none() {
            return Err(format!("--crop {rect:?} 格式應為 x,y,w,h（w、h > 0）").into());
        }
    }
    if view == "crop" && image.is_none() {
        return Err("--view crop 需要 --image".into());
    }
    let config = flag_value(args, "--config").map(PathBuf::from);
    if let Some(path) = &config {
        if !path.is_file() {
            return Err(format!("找不到 config {}", path.display()).into());
        }
    }
    let mut name = flag_value(args, "--name").unwrap_or_else(|| view.clone());
    if !name.ends_with(".png") {
        name.push_str(".png");
    }
    let out = flag_value(args, "--out")
        .map(PathBuf::from)
        .unwrap_or_else(|| scratch_dir().join("shots"));
    fs::create_dir_all(&out)?;

    // A throwaway XDG root per run keeps screenshots reproducible; --config
    // seeds the settings that change layout (list position, density, …).
    let root = scratch_dir().join("shot");
    let _ = fs::remove_dir_all(&root);
    let config_home = root.join("config");
    let state_home = root.join("state");
    let cache_home = root.join("cache");
    fs::create_dir_all(config_home.join("image-viewer"))?;
    fs::create_dir_all(&state_home)?;
    fs::create_dir_all(&cache_home)?;
    if let Some(source) = &config {
        fs::copy(source, config_home.join("image-viewer/config.toml"))?;
    }

    let (cargo_home, target_dir) = shot_cargo_env();
    println!(
        "建置 debug image-viewer…（target {}）",
        target_dir.display()
    );
    let build = Command::new(env!("CARGO"))
        .args(["build", "--quiet", "--bin", "image-viewer"])
        .current_dir(repo_root())
        .env("CARGO_HOME", &cargo_home)
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()?;
    if !build.success() {
        return Err("cargo build 失敗".into());
    }
    let bin = target_dir
        .join("debug")
        .join(format!("image-viewer{}", std::env::consts::EXE_SUFFIX));
    if !bin.is_file() {
        return Err(format!("找不到 {}", bin.display()).into());
    }

    let shot_path = out.join(&name);
    let _ = fs::remove_file(&shot_path);
    // `timeout` keeps a hung window from blocking the session; the debug
    // harness closes itself after the screenshot.
    let mut command = if Command::new("timeout").arg("--version").output().is_ok() {
        let mut command = Command::new("timeout");
        command.arg(SHOT_TIMEOUT_SECS.to_string()).arg(&bin);
        command
    } else {
        Command::new(&bin)
    };
    command
        .env("IMAGE_VIEWER_SHOT", &shot_path)
        .env("IMAGE_VIEWER_START_VIEW", &view)
        .env("XDG_CONFIG_HOME", &config_home)
        .env("XDG_STATE_HOME", &state_home)
        .env("XDG_CACHE_HOME", &cache_home);
    if let Some(rect) = &crop {
        command.env("IMAGE_VIEWER_CROP_RECT", rect);
    }
    if dump {
        command.env("IMAGE_VIEWER_DUMP_LAYOUT", "1");
    }
    if let Some(image) = &image {
        command.arg(image);
    }

    let output = command.output()?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    for line in stderr.lines() {
        if line.starts_with("layout:") || line.starts_with("shot ") {
            println!("{line}");
        }
    }
    let written = fs::metadata(&shot_path).map(|meta| meta.len()).unwrap_or(0);
    if !output.status.success() || written == 0 {
        println!("exit: {}", output.status);
        for line in stderr.lines().take(40) {
            println!("stderr: {line}");
        }
        for line in String::from_utf8_lossy(&output.stdout).lines().take(10) {
            println!("stdout: {line}");
        }
        let log = state_home.join("image-viewer/log/latest.log");
        if let Ok(text) = fs::read_to_string(&log) {
            for line in text.lines().rev().take(15).collect::<Vec<_>>().iter().rev() {
                println!("log: {line}");
            }
        }
        return Err(format!("沒有產生 {}", shot_path.display()).into());
    }
    let shown = shot_path
        .strip_prefix(repo_root())
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| shot_path.display().to_string());
    println!("shot: {shown} ({written} bytes)");
    Ok(())
}

/// Cargo needs both variables inside the repo: `~/.cargo` is read-only and the
/// harness presets a read-only `CARGO_TARGET_DIR` (docs/agents/environment.md).
fn shot_cargo_env() -> (PathBuf, PathBuf) {
    let scratch = scratch_dir();
    let default_home = std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join(".cargo"))
        .unwrap_or_default();
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .unwrap_or(default_home);
    let cargo_home = if writable_dir(&cargo_home) {
        cargo_home
    } else {
        scratch.join("cargo-home")
    };
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .filter(|dir| writable_dir(dir))
        .unwrap_or_else(|| scratch.join("target-shared"));
    (cargo_home, target_dir)
}

fn writable_dir(dir: &Path) -> bool {
    let mut probe = dir.to_path_buf();
    while !probe.exists() {
        match probe.parent() {
            Some(parent) => probe = parent.to_path_buf(),
            None => return false,
        }
    }
    let file = probe.join(format!(".xtask-probe-{}", std::process::id()));
    match fs::File::create(&file) {
        Ok(_) => {
            let _ = fs::remove_file(&file);
            true
        }
        Err(_) => false,
    }
}

fn parse_crop(value: &str) -> Option<(u32, u32, u32, u32)> {
    let parts: Vec<&str> = value.split(',').map(str::trim).collect();
    let [x, y, w, h] = parts.as_slice() else {
        return None;
    };
    let rect = (
        x.parse().ok()?,
        y.parse().ok()?,
        w.parse().ok()?,
        h.parse().ok()?,
    );
    (rect.2 > 0 && rect.3 > 0).then_some(rect)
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
    // `/proc` is Linux-specific. A Windows process started from a WSL
    // directory resolves `/proc/...` through the `\\wsl.localhost` share and
    // would report WSL's CPU and memory as if they were the host's.
    if cfg!(target_os = "linux") {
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
    bench_v11();
    let baseline = if cfg!(windows) {
        "Windows CPU-only"
    } else {
        "WSLg/software rasterizer"
    };
    println!("\n> {baseline} numbers are a regression baseline, not a release gate (§4.5).");
    Ok(())
}

/// v1.1 decoder cases (spec §4.5). Fixtures live under `.worktrees/_scratch`;
/// a missing fixture is reported, never treated as a failure.
fn bench_v11() {
    println!("\n## v1.1 decoders");
    println!(
        "- features: avif={} psd={} raw={}",
        cfg!(feature = "avif"),
        cfg!(feature = "psd"),
        cfg!(feature = "raw")
    );
    println!(
        "- deps: jxl-oxide 0.12.6, resvg 0.51, avif-decode 3.0.0, avif-parse 2.1, psd 0.3.5, rawler 0.8.0"
    );
    let scratch = scratch_dir();
    let svg_bench = scratch.join("fixtures/bench-24mp.svg");
    if !svg_bench.exists() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="6000" height="4000" viewBox="0 0 6000 4000">
<defs><linearGradient id="g"><stop offset="0" stop-color="#e33"/><stop offset="1" stop-color="#36f"/></linearGradient></defs>
<rect width="6000" height="4000" fill="url(#g)"/>
<g fill="none" stroke="#fff" stroke-width="6">
<circle cx="1500" cy="1200" r="700"/><circle cx="4500" cy="2800" r="900"/>
<path d="M200 3800 L3000 300 L5800 3800 Z"/><path d="M0 0 L6000 4000 M6000 0 L0 4000"/>
</g></svg>"##;
        let _ = fs::create_dir_all(scratch.join("fixtures"));
        let _ = fs::write(&svg_bench, svg);
    }
    let cases: &[(&str, PathBuf)] = &[
        ("JXL 8 MP", scratch.join("research-jxl/gradient-8mp.jxl")),
        ("JXL 24 MP", scratch.join("research-jxl/noise-24mp.jxl")),
        (
            "AVIF 24 MP",
            scratch.join("research-avif/fixtures/24mp-q60.avif"),
        ),
        (
            "PSD 24 MP",
            scratch.join("research-psd/fixtures/rgb24mp-rle.psd"),
        ),
        ("SVG 24 MP", svg_bench),
    ];
    for (label, path) in cases {
        if !path.is_file() {
            println!("- {label}: skipped (fixture missing: {})", path.display());
            continue;
        }
        let started = Instant::now();
        match image_viewer::decode::open_source(path) {
            Ok((mut source, _metadata)) => {
                let meta = source.meta().clone();
                let request = RenderRequest {
                    max_dimension: None,
                    quality: DecodeQuality::Full,
                };
                match source.frame(0, &request) {
                    Ok(frame) => println!(
                        "- {label}: {:.0} ms, {}x{} ({})",
                        started.elapsed().as_secs_f64() * 1000.0,
                        frame.width,
                        frame.height,
                        meta.format.display_name()
                    ),
                    Err(error) => println!("- {label}: decode failed: {}", error.log_line()),
                }
                let start = Instant::now();
                match image_viewer::decode::decode_thumbnail(path, meta.format, 256) {
                    Ok((rgba, size, _)) => {
                        match image_viewer::render::thumbnail_rgba(&rgba, size, 256) {
                            Ok((_, thumb)) => println!(
                                "- {label} thumbnail: {:.0} ms, {}x{}",
                                start.elapsed().as_secs_f64() * 1000.0,
                                thumb.w,
                                thumb.h
                            ),
                            Err(error) => {
                                println!("- {label} thumbnail: resize failed: {}", error.log_line())
                            }
                        }
                    }
                    Err(error) => {
                        println!("- {label} thumbnail: failed: {}", error.log_line())
                    }
                }
            }
            Err(error) => println!("- {label}: open failed: {}", error.log_line()),
        }
    }
    bench_pdf(scratch);
}

fn bench_pdf(scratch: PathBuf) {
    let a4 = scratch.join("research-pdf/fixtures/a4.pdf");
    let pages = scratch.join("research-pdf/fixtures/pages12.pdf");
    if !a4.is_file() {
        println!("- PDF: skipped (fixture missing: {})", a4.display());
        return;
    }
    let Ok((mut source, _metadata)) = image_viewer::decode::open_source(&a4) else {
        println!("- PDF: open failed");
        return;
    };
    let meta = source.meta().clone();
    let long = meta.size.w.max(meta.size.h);
    for (label, long_edge) in [
        (
            "PDF A4 150 dpi",
            (meta.size.w as f32 * 150.0 / 96.0).round() as u32,
        ),
        ("PDF A4 100% (96 dpi)", long),
        ("PDF A4 400%", long * 4),
    ] {
        let request = RenderRequest {
            max_dimension: Some(long_edge),
            quality: DecodeQuality::Full,
        };
        let start = Instant::now();
        match source.frame(0, &request) {
            Ok(frame) => println!(
                "- {label}: {:.0} ms, {}x{}",
                start.elapsed().as_secs_f64() * 1000.0,
                frame.width,
                frame.height
            ),
            Err(error) => println!("- {label}: failed: {}", error.log_line()),
        }
    }
    let start = Instant::now();
    match image_viewer::decode::decode_thumbnail(&a4, Format::Pdf, 256) {
        Ok((rgba, size, _)) => match image_viewer::render::thumbnail_rgba(&rgba, size, 256) {
            Ok((_, thumb)) => println!(
                "- PDF thumbnail: {:.0} ms, {}x{}",
                start.elapsed().as_secs_f64() * 1000.0,
                thumb.w,
                thumb.h
            ),
            Err(error) => println!("- PDF thumbnail: resize failed: {}", error.log_line()),
        },
        Err(error) => println!("- PDF thumbnail: failed: {}", error.log_line()),
    }
    if pages.is_file() {
        if let Ok((mut source, _)) = image_viewer::decode::open_source(&pages) {
            let request = RenderRequest {
                max_dimension: Some(1241),
                quality: DecodeQuality::Full,
            };
            let start = Instant::now();
            match source.frame(1, &request) {
                Ok(_) => println!(
                    "- PDF page switch (2 / 12): {:.0} ms",
                    start.elapsed().as_secs_f64() * 1000.0
                ),
                Err(error) => println!("- PDF page switch: failed: {}", error.log_line()),
            }
        }
    }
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
