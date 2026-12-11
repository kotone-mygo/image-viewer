//! PDF via `pdfinfo` / `pdftoppm` (v1.1 slice S1, spec §3.2–§3.7, §4.2).
//!
//! - `pdfinfo` supplies the page count, encryption flag and the CropBox page
//!   size. `open` parses the first page from the plain probe; later pages come
//!   from `pdfinfo -f N -l N`.
//! - Pages render to PPM (`-cropbox -singlefile`) and convert to RGBA8.
//!   `/Rotate` is baked into the raster, so `Frame.orientation` is always
//!   `Normal`; `SourceMeta.size` swaps axes for `/Rotate` 90/270 and is the
//!   page size in 96 dpi pixels (spec §3.2).
//! - `RenderRequest::max_dimension = Some(n)` maps to `pdftoppm -scale-to n`
//!   (long edge ≤ n). Targets that land exactly on an integer-dpi long edge
//!   (Actual Size = 96 dpi) use `-r` so both axes match `SourceMeta.size`.
//!   Only when that would exceed the 600 dpi / 64 MP caps (spec §3.4) does the
//!   decoder clamp, switching to `-r` for the dpi cap.
//! - At most three poppler children run process-wide (§3.5); a 64 MB LRU
//!   cache holds decoded pages keyed by page + render recipe (§3.7).

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use crate::core::{
    Capabilities, Format, Frame, ImageSource, Orientation, RenderRequest, Size, SourceMeta,
    ViewerError,
};

use super::metadata::SourceMetadata;
use super::subprocess;

const INFO_TIMEOUT: Duration = Duration::from_secs(5);
const RENDER_TIMEOUT: Duration = Duration::from_secs(10);
/// `SourceMeta.size` and Actual Size use 96 dpi (spec §3.2, §3.4).
const ACTUAL_DPI: u32 = 96;
/// Default/full render without a requested dimension uses 150 dpi.
const DEFAULT_DPI: u32 = 150;
/// PDF renders are capped at 600 dpi and 64 MP per call (spec §3.4).
const MAX_DPI: u32 = 600;
const MAX_RENDER_PIXELS: u64 = 64_000_000;
/// Decoded-page LRU budget (spec §3.7).
const PAGE_CACHE_BYTES: usize = 64 * 1024 * 1024;
/// At most three `pdftoppm` children globally, including both thumbnail lanes.
const MAX_POPPLER_PROCESSES: usize = 3;

/// Probe `pdftoppm -v` once per process (spec §2.3). `poppler-utils` ships
/// both tools, so this also covers `pdfinfo`.
pub fn available() -> bool {
    subprocess::tool_available("pdftoppm")
}

pub fn open(path: &Path, _metadata: SourceMetadata) -> Result<Box<dyn ImageSource>, ViewerError> {
    Ok(Box::new(PdfSource::open(path, _metadata)?))
}

/// Thumbnail path: render only page 1 at `max_dimension` (spec §4.3).
pub fn thumbnail(
    path: &Path,
    max_dimension: u32,
) -> Result<(Vec<u8>, Size, Orientation), ViewerError> {
    let path = absolute_path(path);
    // `-scale-to 0` silently means 150 dpi (research §3.2), so never pass zero.
    let long_edge = max_dimension.max(1);
    let mut args = page_range_args(1);
    args.push("-scale-to".into());
    args.push(long_edge.to_string().into());
    args.push("-singlefile".into());
    let (rgba, size) = render_ppm(&path, &args)?;
    Ok((rgba, size, Orientation::Normal))
}

pub struct PdfSource {
    path: PathBuf,
    page_count: u32,
    meta: SourceMeta,
    geometries: HashMap<u32, PageGeom>,
    cache: PageCache,
}

impl PdfSource {
    fn open(path: &Path, _metadata: SourceMetadata) -> Result<PdfSource, ViewerError> {
        let path = absolute_path(path);
        let text = pdfinfo(&path, None)?;
        let info = parse_info(&text);
        if info.encrypted {
            return Err(encrypted());
        }
        let page_count = match info.pages {
            Some(0) | None => {
                return Err(ViewerError::corrupt(
                    "pdfinfo reported no pages (spec §3.6)",
                ))
            }
            Some(pages) => pages,
        };
        let first = info
            .geom
            .ok_or_else(|| ViewerError::corrupt("pdfinfo reported no page size"))?;
        let mut geometries = HashMap::new();
        geometries.insert(0, first);
        Ok(PdfSource {
            path,
            page_count,
            meta: source_meta(page_count, 0, first),
            geometries,
            cache: PageCache::new(PAGE_CACHE_BYTES),
        })
    }

    fn page_meta(&mut self, index: u32) -> Result<SourceMeta, ViewerError> {
        let geom = self.geometry(index)?;
        Ok(source_meta(self.page_count, index, geom))
    }

    fn frame(&mut self, index: u32, req: &RenderRequest) -> Result<Frame, ViewerError> {
        let geom = self.geometry(index)?;
        let mode = render_mode(geom, req.max_dimension);
        // Reject impossible sizes before poppler allocates them (spec §3.6).
        super::check_size(mode.size(geom), Format::Pdf)?;
        let (size, rgba) = match self.cache.get(index, mode) {
            Some(hit) => hit,
            None => {
                let mut args = page_range_args(index + 1);
                args.push(mode.flag().into());
                args.push(mode.value().to_string().into());
                args.push("-cropbox".into());
                args.push("-singlefile".into());
                let (rgba, size) = render_ppm(&self.path, &args)?;
                super::check_size(size, Format::Pdf)?;
                self.cache.insert(index, mode, size, &rgba);
                (size, rgba)
            }
        };
        Ok(super::frame(
            size.w,
            size.h,
            rgba,
            Orientation::Normal,
            None,
            None,
        ))
    }

    fn geometry(&mut self, index: u32) -> Result<PageGeom, ViewerError> {
        if index >= self.page_count {
            return Err(ViewerError::internal(format!(
                "page {index} out of range ({} pages)",
                self.page_count
            )));
        }
        if let Some(geom) = self.geometries.get(&index) {
            return Ok(*geom);
        }
        let text = pdfinfo(&self.path, Some(index))?;
        let number = index + 1;
        let geom = parse_page_geom(&text, number).ok_or_else(|| {
            ViewerError::corrupt(format!("pdfinfo reported no size for page {number}"))
        })?;
        self.geometries.insert(index, geom);
        Ok(geom)
    }
}

impl ImageSource for PdfSource {
    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn page_meta(&mut self, index: u32) -> Result<SourceMeta, ViewerError> {
        PdfSource::page_meta(self, index)
    }

    fn frame(&mut self, index: u32, req: &RenderRequest) -> Result<Frame, ViewerError> {
        PdfSource::frame(self, index, req)
    }
}

fn source_meta(page_count: u32, page: u32, geom: PageGeom) -> SourceMeta {
    let mut meta = super::meta(
        Format::Pdf,
        geom.size_at_dpi(ACTUAL_DPI),
        Orientation::Normal,
        None,
        page_count,
        Vec::new(),
        Capabilities {
            scalable_render: true,
            animation: false,
            multi_page: page_count > 1,
            editable: false,
        },
    );
    // `super::meta` always sets page 0 (spec §3.2).
    meta.page = page;
    meta
}

fn encrypted() -> ViewerError {
    ViewerError::Unsupported {
        format: Format::Pdf,
        detail: "encrypted".to_owned(),
    }
}

// ------------------------------------------------------------ page geometry

#[derive(Clone, Copy, Debug, PartialEq)]
struct PageGeom {
    width_pts: f64,
    height_pts: f64,
    /// Normalized `/Rotate`: 0, 90, 180 or 270.
    rotation: u16,
}

impl PageGeom {
    fn long_edge(self) -> f64 {
        self.width_pts.max(self.height_pts)
    }

    fn swaps_axes(self) -> bool {
        matches!(self.rotation % 360, 90 | 270)
    }

    /// 96/150/600 dpi pixel size, matching `pdftoppm -r` (`ceil(pt*dpi/72)`).
    fn size_at_dpi(self, dpi: u32) -> Size {
        let scale = f64::from(dpi) / 72.0;
        self.oriented(px(self.width_pts * scale), px(self.height_pts * scale))
    }

    /// `-scale-to n` pixel size: the long edge is exactly `n`, `pdftoppm`
    /// rounds the short edge up (research §3.2).
    fn size_at_scale_to(self, long_edge: u32) -> Size {
        let scale = f64::from(long_edge) / self.long_edge().max(f64::MIN_POSITIVE);
        let width = px(self.width_pts * scale).min(long_edge);
        let height = px(self.height_pts * scale).min(long_edge);
        self.oriented(width, height)
    }

    fn oriented(self, width: u32, height: u32) -> Size {
        if self.swaps_axes() {
            Size::new(height, width)
        } else {
            Size::new(width, height)
        }
    }
}

fn px(value: f64) -> u32 {
    if !value.is_finite() || value <= 0.0 {
        0
    } else if value >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        value.ceil() as u32
    }
}

/// How one page render is requested; also the cache key recipe (spec §3.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RenderMode {
    Dpi(u32),
    ScaleTo(u32),
}

impl RenderMode {
    fn flag(self) -> &'static str {
        match self {
            RenderMode::Dpi(_) => "-r",
            RenderMode::ScaleTo(_) => "-scale-to",
        }
    }

    fn value(self) -> u32 {
        match self {
            RenderMode::Dpi(dpi) | RenderMode::ScaleTo(dpi) => dpi,
        }
    }

    fn size(self, geom: PageGeom) -> Size {
        match self {
            RenderMode::Dpi(dpi) => geom.size_at_dpi(dpi),
            RenderMode::ScaleTo(long_edge) => geom.size_at_scale_to(long_edge),
        }
    }
}

/// Map a `RenderRequest.max_dimension` onto `pdftoppm` (spec §3.4):
/// `Some(n)` renders at `-scale-to n`; `None` renders the full page at 150 dpi.
/// A request whose long edge is exactly an integer-dpi size (Actual Size =
/// 96 dpi) renders with `-r` so both axes match `SourceMeta.size`. Over the
/// 600 dpi cap the render switches to `-r`; the 64 MP cap lowers the dpi/edge
/// instead of failing, so the GPU can upscale the result.
fn render_mode(geom: PageGeom, max_dimension: Option<u32>) -> RenderMode {
    let Some(requested) = max_dimension else {
        return RenderMode::Dpi(DEFAULT_DPI);
    };
    let long_edge = requested.max(1);
    let implied_dpi = f64::from(long_edge) * 72.0 / geom.long_edge().max(f64::MIN_POSITIVE);
    if implied_dpi > f64::from(MAX_DPI) {
        return RenderMode::Dpi(capped_dpi(geom, MAX_DPI));
    }
    // Actual Size (and any request that lands exactly on an integer-dpi long
    // edge) renders with `-r` so both axes match `SourceMeta.size`; `-scale-to
    // n` preserves the page aspect but rounds the short edge independently.
    let dpi = implied_dpi.round() as u32;
    if dpi >= 1 {
        let size = geom.size_at_dpi(dpi);
        if size.w.max(size.h) == long_edge {
            return RenderMode::Dpi(capped_dpi(geom, dpi));
        }
    }
    if geom.size_at_scale_to(long_edge).area() > MAX_RENDER_PIXELS {
        return RenderMode::ScaleTo(capped_edge(geom, long_edge));
    }
    RenderMode::ScaleTo(long_edge)
}

fn capped_dpi(geom: PageGeom, start: u32) -> u32 {
    let mut dpi = start;
    loop {
        let area = geom.size_at_dpi(dpi).area();
        if area <= MAX_RENDER_PIXELS || dpi <= 1 {
            return dpi;
        }
        let factor = (MAX_RENDER_PIXELS as f64 / area as f64).sqrt();
        let next = (f64::from(dpi) * factor).floor() as u32;
        dpi = next.clamp(1, dpi - 1);
    }
}

fn capped_edge(geom: PageGeom, start: u32) -> u32 {
    let mut edge = start;
    loop {
        let area = geom.size_at_scale_to(edge).area();
        if area <= MAX_RENDER_PIXELS || edge <= 1 {
            return edge;
        }
        let factor = (MAX_RENDER_PIXELS as f64 / area as f64).sqrt();
        let next = (f64::from(edge) * factor).floor() as u32;
        edge = next.clamp(1, edge - 1);
    }
}

// ---------------------------------------------------------------- parsing

#[derive(Debug, Default)]
struct Info {
    pages: Option<u32>,
    encrypted: bool,
    geom: Option<PageGeom>,
}

fn parse_info(text: &str) -> Info {
    let mut info = Info::default();
    let mut size = None;
    let mut rotation = None;
    for line in text.lines() {
        let line = line.trim_start();
        if let Some(value) = line.strip_prefix("Pages:") {
            info.pages = value.trim().parse().ok();
        } else if let Some(value) = line.strip_prefix("Encrypted:") {
            info.encrypted = value.trim_start().starts_with("yes");
        } else if let Some((page, value)) = page_field(line) {
            // Per-page lines only appear with `-f`/`-l`; the plain probe has
            // the document-level `Page size:`/`Page rot:` pair.
            if page.is_some() {
                continue;
            }
            if let Some(value) = value.strip_prefix("size:") {
                size = parse_points(value);
            } else if let Some(value) = value.strip_prefix("rot:") {
                rotation = parse_rotation(value);
            }
        }
    }
    info.geom = size.map(|(width_pts, height_pts)| PageGeom {
        width_pts,
        height_pts,
        rotation: rotation.unwrap_or(0),
    });
    info
}

/// Parse one page's `Page N size:`/`Page N rot:` output (`pdfinfo -f N -l N`).
fn parse_page_geom(text: &str, page: u32) -> Option<PageGeom> {
    let mut size = None;
    let mut rotation = None;
    for line in text.lines() {
        let Some((number, value)) = page_field(line.trim_start()) else {
            continue;
        };
        if number != Some(page) {
            continue;
        }
        if let Some(value) = value.strip_prefix("size:") {
            size = parse_points(value);
        } else if let Some(value) = value.strip_prefix("rot:") {
            rotation = parse_rotation(value);
        }
    }
    let (width_pts, height_pts) = size?;
    Some(PageGeom {
        width_pts,
        height_pts,
        rotation: rotation.unwrap_or(0),
    })
}

/// Split `Page size: …` / `Page    7 size: …` into (page, rest-with-field).
fn page_field(line: &str) -> Option<(Option<u32>, &str)> {
    let rest = line.strip_prefix("Page")?;
    let rest = rest.trim_start();
    if rest.starts_with("size:") || rest.starts_with("rot:") {
        return Some((None, rest));
    }
    let (number, rest) = rest.split_once(char::is_whitespace)?;
    let number = number.parse().ok()?;
    Some((Some(number), rest.trim_start()))
}

/// `595.276 x 841.89 pts (A4)` → points. Zero or negative sizes are rejected
/// so a bad probe becomes `Corrupt` instead of a zero-pixel render.
fn parse_points(value: &str) -> Option<(f64, f64)> {
    let (width, rest) = value.split_once('x')?;
    let width: f64 = width.trim().parse().ok()?;
    let height: f64 = rest.split_whitespace().next()?.parse().ok()?;
    if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 {
        Some((width, height))
    } else {
        None
    }
}

fn parse_rotation(value: &str) -> Option<u16> {
    let degrees: i64 = value.split_whitespace().next()?.parse().ok()?;
    Some(match degrees.rem_euclid(360) {
        90 => 90,
        180 => 180,
        270 => 270,
        _ => 0,
    })
}

/// Parse `pdftoppm`'s P6 RGB output into RGBA8 (spec §4.2).
fn parse_ppm(data: &[u8]) -> Result<(Vec<u8>, Size), ViewerError> {
    let mut scanner = Scanner { data, pos: 0 };
    let magic = scanner
        .token()
        .ok_or_else(|| ViewerError::corrupt("PPM header is missing"))?;
    if magic != b"P6" {
        let variant = String::from_utf8_lossy(magic);
        return Err(ViewerError::corrupt(format!(
            "unsupported PPM variant {variant}"
        )));
    }
    let width = scanner
        .number()
        .ok_or_else(|| ViewerError::corrupt("PPM width is missing"))?;
    let height = scanner
        .number()
        .ok_or_else(|| ViewerError::corrupt("PPM height is missing"))?;
    let maxval = scanner
        .number()
        .ok_or_else(|| ViewerError::corrupt("PPM maxval is missing"))?;
    if maxval != 255 {
        return Err(ViewerError::corrupt("PPM maxval is not 255"));
    }
    let size = Size::new(width, height);
    super::check_size(size, Format::Pdf)?;
    // Exactly one whitespace byte separates the header from the raster.
    if scanner.pos >= data.len() || !data[scanner.pos].is_ascii_whitespace() {
        return Err(ViewerError::corrupt("PPM header is truncated"));
    }
    let mut start = scanner.pos + 1;
    if data[scanner.pos] == b'\r' && start < data.len() && data[start] == b'\n' {
        start += 1;
    }
    let raster = &data[start..];
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .ok_or_else(|| ViewerError::corrupt("PPM dimensions overflow"))?;
    let expected = pixels
        .checked_mul(3)
        .and_then(|bytes| usize::try_from(bytes).ok())
        .ok_or_else(|| ViewerError::corrupt("PPM dimensions overflow"))?;
    if raster.len() < expected {
        return Err(ViewerError::corrupt("PPM raster is truncated"));
    }
    if raster.len() > expected {
        return Err(ViewerError::corrupt("PPM raster has trailing bytes"));
    }
    let mut rgba = Vec::with_capacity(expected / 3 * 4);
    for pixel in raster.as_chunks::<3>().0 {
        rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
    }
    Ok((rgba, size))
}

struct Scanner<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Scanner<'a> {
    fn skip_space(&mut self) {
        loop {
            while self.pos < self.data.len() && self.data[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            if self.pos < self.data.len() && self.data[self.pos] == b'#' {
                while self.pos < self.data.len() && self.data[self.pos] != b'\n' {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn token(&mut self) -> Option<&'a [u8]> {
        self.skip_space();
        let start = self.pos;
        while self.pos < self.data.len()
            && !self.data[self.pos].is_ascii_whitespace()
            && self.data[self.pos] != b'#'
        {
            self.pos += 1;
        }
        (self.pos > start).then(|| &self.data[start..self.pos])
    }

    fn number(&mut self) -> Option<u32> {
        let token = self.token()?;
        std::str::from_utf8(token).ok()?.parse().ok()
    }
}

// ------------------------------------------------------------- subprocesses

/// Run a poppler tool under the process-wide three-child gate (§3.5).
fn run_poppler(
    tool: &'static str,
    args: &[OsString],
    timeout: Duration,
    capture_stdout: bool,
) -> Result<subprocess::Output, ViewerError> {
    let _slot = poppler_slot();
    subprocess::run(tool, args, timeout, capture_stdout)
}

struct PopplerGate {
    permits: Mutex<usize>,
    released: Condvar,
}

fn poppler_gate() -> &'static PopplerGate {
    static GATE: OnceLock<PopplerGate> = OnceLock::new();
    GATE.get_or_init(|| PopplerGate {
        permits: Mutex::new(MAX_POPPLER_PROCESSES),
        released: Condvar::new(),
    })
}

struct PopplerSlot;

fn poppler_slot() -> PopplerSlot {
    let gate = poppler_gate();
    let mut permits = gate.permits.lock().unwrap_or_else(PoisonError::into_inner);
    while *permits == 0 {
        permits = gate
            .released
            .wait(permits)
            .unwrap_or_else(PoisonError::into_inner);
    }
    *permits -= 1;
    PopplerSlot
}

impl Drop for PopplerSlot {
    fn drop(&mut self) {
        let gate = poppler_gate();
        let mut permits = gate.permits.lock().unwrap_or_else(PoisonError::into_inner);
        *permits += 1;
        gate.released.notify_one();
    }
}

fn pdfinfo(path: &Path, page: Option<u32>) -> Result<String, ViewerError> {
    let mut args: Vec<OsString> = Vec::new();
    if let Some(index) = page {
        let number = (index + 1).to_string();
        args.push("-f".into());
        args.push(number.clone().into());
        args.push("-l".into());
        args.push(number.into());
    }
    args.push(path.as_os_str().to_owned());
    let output =
        run_poppler("pdfinfo", &args, INFO_TIMEOUT, true).map_err(|error| match error {
            ViewerError::External {
                tool,
                status: Some(_),
                stderr_tail,
            } => {
                if password_error(&stderr_tail) {
                    encrypted()
                } else {
                    // A corrupt PDF is a `Corrupt` file, not an external tool
                    // failure (spec §3.6, research §7).
                    ViewerError::Corrupt {
                        detail: format!("{tool}: {stderr_tail}"),
                    }
                }
            }
            other => other,
        })?;
    log_output("pdfinfo", &output);
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Spawn one `pdftoppm` render, read `<prefix>.ppm` and convert it to RGBA8.
/// The scratch directory (and a partial file after a kill) is removed on drop.
fn render_ppm(path: &Path, args: &[OsString]) -> Result<(Vec<u8>, Size), ViewerError> {
    let scratch = subprocess::ScratchDir::new("pdf")?;
    let prefix = scratch.path().join("page");
    let mut full = Vec::with_capacity(args.len() + 2);
    full.extend_from_slice(args);
    full.push(path.as_os_str().to_owned());
    full.push(prefix.as_os_str().to_owned());
    let output =
        run_poppler("pdftoppm", &full, RENDER_TIMEOUT, false).map_err(|error| match error {
            ViewerError::External {
                status: Some(_),
                stderr_tail,
                ..
            } if password_error(&stderr_tail) => encrypted(),
            other => other,
        })?;
    log_output("pdftoppm", &output);
    let ppm = prefix.with_extension("ppm");
    let bytes = std::fs::read(&ppm).map_err(|error| ViewerError::Io {
        path: ppm,
        kind: error.kind(),
    })?;
    parse_ppm(&bytes)
}

/// Successful poppler runs can still print warnings; the tail goes to the log
/// only (spec §5.8), never to a user-facing string.
fn log_output(tool: &'static str, output: &subprocess::Output) {
    if !output.stderr_tail.is_empty() {
        tracing::debug!(
            tool,
            status = ?output.status,
            stderr_tail = %output.stderr_tail,
            "poppler stderr"
        );
    }
}

fn page_range_args(page: u32) -> Vec<OsString> {
    let number = page.to_string();
    vec![
        "-f".into(),
        number.clone().into(),
        "-l".into(),
        number.into(),
    ]
}

fn password_error(stderr: &str) -> bool {
    stderr.to_ascii_lowercase().contains("password")
}

fn absolute_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

// -------------------------------------------------------------- page cache

struct CacheEntry {
    page: u32,
    mode: RenderMode,
    size: Size,
    rgba: Vec<u8>,
    used: u64,
}

/// Byte-LRU for decoded pages. Only RGBA bytes are accounted (spec §3.7).
struct PageCache {
    capacity: usize,
    bytes: usize,
    clock: u64,
    entries: Vec<CacheEntry>,
}

impl PageCache {
    fn new(capacity: usize) -> PageCache {
        PageCache {
            capacity,
            bytes: 0,
            clock: 0,
            entries: Vec::new(),
        }
    }

    fn get(&mut self, page: u32, mode: RenderMode) -> Option<(Size, Vec<u8>)> {
        self.clock = self.clock.wrapping_add(1);
        let clock = self.clock;
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.page == page && entry.mode == mode)?;
        entry.used = clock;
        Some((entry.size, entry.rgba.clone()))
    }

    fn insert(&mut self, page: u32, mode: RenderMode, size: Size, rgba: &[u8]) {
        if rgba.len() > self.capacity {
            return;
        }
        self.entries
            .retain(|entry| !(entry.page == page && entry.mode == mode));
        self.bytes = self.entries.iter().map(|entry| entry.rgba.len()).sum();
        while self.bytes + rgba.len() > self.capacity {
            let Some(index) = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(index, _)| index)
            else {
                return;
            };
            let removed = self.entries.remove(index);
            self.bytes = self.bytes.saturating_sub(removed.rgba.len());
        }
        self.clock = self.clock.wrapping_add(1);
        self.entries.push(CacheEntry {
            page,
            mode,
            size,
            rgba: rgba.to_vec(),
            used: self.clock,
        });
        self.bytes += rgba.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::DecodeQuality;

    fn fixture(name: &str) -> Option<PathBuf> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".worktrees/_scratch/research-pdf/fixtures")
            .join(name);
        path.is_file().then_some(path)
    }

    fn open_fixture(name: &str) -> Option<PdfSource> {
        if !available() {
            return None;
        }
        let path = fixture(name)?;
        Some(PdfSource::open(&path, SourceMetadata::default()).expect("fixture opens"))
    }

    fn open_error(name: &str) -> Option<ViewerError> {
        if !available() {
            return None;
        }
        let path = fixture(name)?;
        match PdfSource::open(&path, SourceMetadata::default()) {
            Ok(_) => panic!("{name} should not open"),
            Err(error) => Some(error),
        }
    }

    #[test]
    fn parses_document_page_size_and_rotation() {
        let text = "Pages:           3\n\
                    Encrypted:       no\n\
                    Page size:       595.276 x 841.89 pts (A4)\n\
                    Page rot:        90\n";
        let info = parse_info(text);
        assert_eq!(info.pages, Some(3));
        assert!(!info.encrypted);
        let geom = info.geom.expect("document page size");
        assert_eq!(geom.size_at_dpi(96), Size::new(1123, 794));
        assert_eq!(geom.size_at_dpi(150), Size::new(1754, 1241));
    }

    #[test]
    fn parses_per_page_size_lines() {
        let text = "Pages:           12\n\
                    Page    2 size:  400 x 500 pts\n\
                    Page    2 rot:   0\n\
                    Page    3 size:  200 x 300 pts\n\
                    Page    3 rot:   180\n";
        let geom = parse_page_geom(text, 2).expect("page 2");
        assert_eq!(geom.size_at_dpi(96), Size::new(534, 667));
        let geom = parse_page_geom(text, 3).expect("page 3");
        assert_eq!(geom.size_at_dpi(96), Size::new(267, 400));
        assert!(parse_page_geom(text, 9).is_none());
        assert!(parse_page_geom("Pages: 1\nPage size: 100 x 200 pts\n", 2).is_none());
        assert!(parse_page_geom("Page 1 size: 0 x 0 pts\n", 1).is_none());
    }

    #[test]
    fn parses_p6_ppm_to_rgba() {
        let (rgba, size) = parse_ppm(b"P6\n2 1\n255\n\xff\x00\x00\x00\xff\x00").expect("ppm");
        assert_eq!(size, Size::new(2, 1));
        assert_eq!(rgba, vec![255, 0, 0, 255, 0, 255, 0, 255]);

        let commented = parse_ppm(b"P6\n# generated\n1 1\n255\n\x00\x00\xff").expect("comment");
        assert_eq!(commented.0, vec![0, 0, 255, 255]);

        assert!(matches!(
            parse_ppm(b"P3\n1 1\n255\n0 0 0\n"),
            Err(ViewerError::Corrupt { .. })
        ));
        assert!(matches!(
            parse_ppm(b"P6\n1 1\n254\n\x00\x00\x00"),
            Err(ViewerError::Corrupt { .. })
        ));
        assert!(matches!(
            parse_ppm(b"P6\n2 1\n255\n\x00\x00\x00"),
            Err(ViewerError::Corrupt { .. })
        ));
        assert!(matches!(
            parse_ppm(b"P6\n1 1\n255\n\x00\x00\x00\x00"),
            Err(ViewerError::Corrupt { .. })
        ));
        assert!(matches!(
            parse_ppm(b"P6\n0 1\n255\n"),
            Err(ViewerError::Corrupt { .. })
        ));
    }

    #[test]
    fn render_mode_follows_max_dimension() {
        let a4 = PageGeom {
            width_pts: 595.276,
            height_pts: 841.89,
            rotation: 0,
        };
        assert_eq!(render_mode(a4, None), RenderMode::Dpi(150));
        // Actual Size lands exactly on the 96 dpi pixel grid.
        assert_eq!(render_mode(a4, Some(1123)), RenderMode::Dpi(96));
        assert_eq!(render_mode(a4, Some(1000)), RenderMode::ScaleTo(1000));
        assert_eq!(render_mode(a4, Some(16384)), RenderMode::Dpi(600));
        assert_eq!(render_mode(a4, Some(0)), RenderMode::ScaleTo(1));
        // Never request a zero edge (`-scale-to 0` means 150 dpi).
        assert!(render_mode(a4, Some(0)).value() > 0);
    }

    #[test]
    fn render_mode_caps_64_megapixels() {
        let square = PageGeom {
            width_pts: 8000.0,
            height_pts: 8000.0,
            rotation: 0,
        };
        let mode = render_mode(square, Some(16384));
        assert!(
            matches!(mode, RenderMode::ScaleTo(edge) if edge < 16384),
            "{mode:?}"
        );
        assert!(mode.size(square).area() <= MAX_RENDER_PIXELS);

        let tall = PageGeom {
            width_pts: 2000.0,
            height_pts: 2000.0,
            rotation: 0,
        };
        let mode = render_mode(tall, Some(20_000));
        assert!(
            matches!(mode, RenderMode::Dpi(dpi) if dpi <= MAX_DPI),
            "{mode:?}"
        );
        assert!(mode.size(tall).area() <= MAX_RENDER_PIXELS);
    }

    #[test]
    fn page_cache_evicts_least_recently_used() {
        let mut cache = PageCache::new(100);
        let size = Size::new(1, 1);
        cache.insert(0, RenderMode::Dpi(150), size, &[0u8; 40]);
        cache.insert(1, RenderMode::Dpi(150), size, &[0u8; 40]);
        assert_eq!(cache.bytes, 80);
        assert!(cache.get(0, RenderMode::Dpi(150)).is_some());
        cache.insert(2, RenderMode::Dpi(150), size, &[0u8; 40]);
        assert_eq!(cache.bytes, 80);
        assert_eq!(cache.entries.len(), 2);
        assert!(cache.get(0, RenderMode::Dpi(150)).is_some());
        assert!(cache.get(1, RenderMode::Dpi(150)).is_none());
        assert!(cache.get(2, RenderMode::Dpi(150)).is_some());
        // Different render recipes are different keys.
        assert!(cache.get(0, RenderMode::ScaleTo(150)).is_none());
        // A page larger than the whole cache is not kept.
        cache.insert(3, RenderMode::Dpi(150), size, &[0u8; 200]);
        assert!(cache.get(3, RenderMode::Dpi(150)).is_none());
        assert_eq!(cache.entries.len(), 2);
    }

    #[test]
    fn a4_meta_is_96_dpi_and_frame_is_150_dpi() {
        let Some(mut source) = open_fixture("a4.pdf") else {
            return;
        };
        let meta = source.meta();
        assert_eq!(meta.format, Format::Pdf);
        assert_eq!(meta.frame_count, 1);
        assert_eq!(meta.page, 0);
        assert_eq!(meta.orientation, Orientation::Normal);
        assert_eq!(meta.size, Size::new(794, 1123));
        assert!(meta.capabilities.scalable_render);
        assert!(!meta.capabilities.multi_page);
        assert!(!meta.capabilities.editable);
        assert!(!meta.capabilities.animation);
        assert!(meta.delays.is_empty());
        assert!(meta.icc_profile.is_none());
        let meta_size = meta.size;

        let frame = source
            .frame(0, &RenderRequest::default())
            .expect("render page 1");
        assert_eq!(frame.size(), Size::new(1241, 1754));
        assert_eq!(frame.orientation, Orientation::Normal);
        assert_eq!(frame.rgba8.len(), 1241 * 1754 * 4);
        assert_eq!(&frame.rgba8[..4], &[255, 255, 255, 255]);
        assert_eq!(source.cache.entries.len(), 1);
        assert_eq!(source.cache.bytes, frame.rgba8.len());

        // A repeated request is served from the page cache.
        source
            .frame(0, &RenderRequest::default())
            .expect("cached page 1");
        assert_eq!(source.cache.entries.len(), 1);

        // Actual Size renders exactly at 96 dpi (engine test invariant).
        let frame = source
            .frame(
                0,
                &RenderRequest {
                    max_dimension: Some(1123),
                    quality: DecodeQuality::Full,
                },
            )
            .expect("render actual size");
        assert_eq!(frame.size(), meta_size);
    }

    #[test]
    fn page_meta_and_scale_to_render_page_12() {
        let Some(mut source) = open_fixture("pages12.pdf") else {
            return;
        };
        assert_eq!(source.meta().frame_count, 12);
        assert!(source.meta().capabilities.multi_page);
        let meta = source.page_meta(5).expect("page 6 meta");
        assert_eq!(meta.page, 5);
        assert_eq!(meta.format, Format::Pdf);
        assert_eq!(meta.frame_count, 12);
        assert_eq!(meta.orientation, Orientation::Normal);
        assert_eq!(meta.size, Size::new(794, 1123));
        assert!(meta.capabilities.multi_page);
        assert!(meta.capabilities.scalable_render);
        assert!(!meta.capabilities.editable);
        assert!(!meta.capabilities.animation);
        assert!(meta.icc_profile.is_none());
        let frame = source
            .frame(
                5,
                &RenderRequest {
                    max_dimension: Some(200),
                    quality: DecodeQuality::Full,
                },
            )
            .expect("render page 6");
        assert_eq!(frame.size(), Size::new(142, 200));
        assert_eq!(frame.rgba8.len(), 142 * 200 * 4);
        assert!(matches!(
            source.page_meta(12),
            Err(ViewerError::Internal { .. })
        ));
        assert!(matches!(
            source.frame(12, &RenderRequest::default()),
            Err(ViewerError::Internal { .. })
        ));
    }

    #[test]
    fn cropbox_and_rotate_are_baked_into_the_raster() {
        let Some(mut cropbox) = open_fixture("cropbox.pdf") else {
            return;
        };
        assert_eq!(cropbox.meta().size, Size::new(660, 990));
        let frame = cropbox
            .frame(0, &RenderRequest::default())
            .expect("render cropbox");
        // MediaBox would be 1241x1754; `-cropbox` must win.
        assert_eq!(frame.size(), Size::new(1032, 1546));

        let Some(mut rotated) = open_fixture("rot90.pdf") else {
            return;
        };
        assert_eq!(rotated.meta().size, Size::new(1123, 794));
        let frame = rotated
            .frame(0, &RenderRequest::default())
            .expect("render rotated");
        assert_eq!(frame.size(), Size::new(1754, 1241));
        assert_eq!(frame.orientation, Orientation::Normal);
    }

    #[test]
    fn encrypted_is_unsupported_and_broken_is_corrupt() {
        let Some(error) = open_error("enc_aes256.pdf") else {
            return;
        };
        assert!(
            matches!(
                error,
                ViewerError::Unsupported {
                    format: Format::Pdf,
                    ..
                }
            ),
            "{error:?}"
        );
        for name in ["corrupt.pdf", "zero.pdf", "count_huge.pdf"] {
            let Some(error) = open_error(name) else {
                continue;
            };
            assert!(
                matches!(error, ViewerError::Corrupt { .. }),
                "{name}: {error:?}"
            );
        }
    }

    #[test]
    fn thumbnail_fits_the_requested_edge() {
        if !available() {
            return;
        }
        let Some(path) = fixture("a4.pdf") else {
            return;
        };
        let (rgba, size, orientation) = thumbnail(&path, 256).expect("thumbnail");
        assert_eq!(size, Size::new(182, 256));
        assert!(size.w <= 256 && size.h <= 256);
        assert_eq!(rgba.len(), 182 * 256 * 4);
        assert_eq!(orientation, Orientation::Normal);
    }

    #[test]
    fn registry_open_source_routes_pdf() {
        if !available() {
            return;
        }
        let Some(path) = fixture("pages12.pdf") else {
            return;
        };
        let (source, _metadata) =
            crate::decode::open_source(&path).expect("registry opens the PDF");
        assert_eq!(source.meta().format, Format::Pdf);
        assert_eq!(source.meta().frame_count, 12);
        assert!(source.meta().capabilities.scalable_render);
    }

    /// Minimal two-page PDF with different MediaBoxes: page 1 200x300 pt,
    /// page 2 400x500 pt. Written to a scratch dir, never into the repo.
    fn write_two_page_pdf(path: &Path) -> std::io::Result<()> {
        let bodies: [&[u8]; 4] = [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 500] >>",
        ];
        let mut out = Vec::from(&b"%PDF-1.7\n"[..]);
        let mut offsets = [0usize; 4];
        for (index, body) in bodies.iter().enumerate() {
            offsets[index] = out.len();
            out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", bodies.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for offset in offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                bodies.len() + 1
            )
            .as_bytes(),
        );
        std::fs::write(path, out)
    }

    #[test]
    fn page_meta_tracks_pages_with_different_sizes() {
        if !available() {
            return;
        }
        let Ok(scratch) = subprocess::ScratchDir::new("pdf-synthetic") else {
            return;
        };
        let path = scratch.path().join("mixed.pdf");
        if write_two_page_pdf(&path).is_err() {
            return;
        }
        let mut source =
            PdfSource::open(&path, SourceMetadata::default()).expect("synthetic pdf opens");
        assert_eq!(source.meta().frame_count, 2);
        assert_eq!(source.meta().size, Size::new(267, 400));
        let second = source.page_meta(1).expect("second page");
        assert_eq!(second.page, 1);
        assert_eq!(second.size, Size::new(534, 667));
        assert!(second.capabilities.scalable_render);
        assert!(second.capabilities.multi_page);
        assert!(!second.capabilities.editable);
        assert_ne!(source.meta().size, second.size);

        let frame = source
            .frame(
                1,
                &RenderRequest {
                    max_dimension: Some(100),
                    quality: DecodeQuality::Full,
                },
            )
            .expect("render second page");
        assert_eq!(frame.size(), Size::new(80, 100));

        // A huge zoom is clamped to 600 dpi instead of erroring (spec §3.4).
        let capped = source
            .frame(
                0,
                &RenderRequest {
                    max_dimension: Some(100_000),
                    quality: DecodeQuality::Full,
                },
            )
            .expect("dpi cap must not error");
        assert_eq!(capped.size(), Size::new(1667, 2500));
    }
}
