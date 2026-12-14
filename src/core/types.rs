use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// Monotonic marker bumped whenever the displayed image changes (spec §3.3).
pub type Generation = u64;

/// Every format the registry knows about, including ones only later stages
/// decode. The extension whitelist is what keeps non-images out of the list.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum Format {
    Jpeg,
    Png,
    WebP,
    Gif,
    Bmp,
    Tiff,
    Ico,
    Qoi,
    Jxl,
    Avif,
    Heic,
    Pdf,
    Psd,
    Svg,
    Raw,
    Video,
    Unknown,
}

impl Format {
    pub const ALL: [Format; 17] = [
        Format::Jpeg,
        Format::Png,
        Format::WebP,
        Format::Gif,
        Format::Bmp,
        Format::Tiff,
        Format::Ico,
        Format::Qoi,
        Format::Jxl,
        Format::Avif,
        Format::Heic,
        Format::Pdf,
        Format::Psd,
        Format::Svg,
        Format::Raw,
        Format::Video,
        Format::Unknown,
    ];

    /// Whether the format can carry per-pixel transparency. The canvas only
    /// paints the checkerboard for these (spec v1.2 §3.8).
    pub fn has_alpha(self) -> bool {
        matches!(
            self,
            Format::Png
                | Format::WebP
                | Format::Gif
                | Format::Ico
                | Format::Jxl
                | Format::Avif
                | Format::Psd
                | Format::Svg
                | Format::Tiff
                | Format::Bmp
                | Format::Qoi
        )
    }

    /// Extensions that make an entry a candidate image. The list includes the
    /// v1.1/v2 formats so the registry can answer `Unavailable` instead of
    /// hiding the file (spec §4.2).
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Format::Jpeg => &["jpg", "jpeg", "jpe", "jfif"],
            Format::Png => &["png", "apng"],
            Format::WebP => &["webp"],
            Format::Gif => &["gif"],
            Format::Bmp => &["bmp", "dib"],
            Format::Tiff => &["tif", "tiff"],
            Format::Ico => &["ico"],
            Format::Qoi => &["qoi"],
            Format::Jxl => &["jxl"],
            Format::Avif => &["avif"],
            Format::Heic => &["heic", "heif", "hif"],
            Format::Pdf => &["pdf"],
            Format::Psd => &["psd", "psb"],
            Format::Svg => &["svg", "svgz"],
            // `rawler::supported_extensions()` (0.8.0); core cannot depend on
            // the optional crate, so the 29 names are mirrored here.
            Format::Raw => &[
                "ari", "arw", "cr2", "cr3", "crm", "crw", "dcr", "dcs", "dng", "erf", "iiq", "kdc",
                "mef", "mos", "mrw", "nef", "nrw", "orf", "ori", "pef", "raf", "raw", "rw2", "rwl",
                "srw", "3fr", "fff", "x3f", "qtk",
            ],
            Format::Video => &[
                "mp4", "m4v", "mov", "mkv", "webm", "avi", "mpg", "mpeg", "wmv", "flv", "ts",
            ],
            Format::Unknown => &[],
        }
    }

    /// Extension → format through the registry's one whitelist.
    pub fn from_extension(ext: &str) -> Option<Format> {
        let ext = ext.trim_start_matches('.').to_ascii_lowercase();
        Format::ALL
            .into_iter()
            .find(|f| f.extensions().contains(&ext.as_str()))
    }

    pub fn from_path(path: &Path) -> Option<Format> {
        path.extension()
            .and_then(|e| e.to_str())
            .and_then(Format::from_extension)
    }

    /// Whether a v1 decoder exists in this build.
    pub fn is_v1(self) -> bool {
        matches!(
            self,
            Format::Jpeg
                | Format::Png
                | Format::WebP
                | Format::Gif
                | Format::Bmp
                | Format::Tiff
                | Format::Ico
                | Format::Qoi
        )
    }

    /// Format name used in banners (spec §5.8).
    pub fn display_name(self) -> &'static str {
        match self {
            Format::Jpeg => "JPEG",
            Format::Png => "PNG",
            Format::WebP => "WebP",
            Format::Gif => "GIF",
            Format::Bmp => "BMP",
            Format::Tiff => "TIFF",
            Format::Ico => "ICO",
            Format::Qoi => "QOI",
            Format::Jxl => "JPEG XL",
            Format::Avif => "AVIF",
            Format::Heic => "HEIC",
            Format::Pdf => "PDF",
            Format::Psd => "PSD",
            Format::Svg => "SVG",
            Format::Raw => "RAW",
            Format::Video => "影片",
            Format::Unknown => "未知格式",
        }
    }

    /// Default output extension when the user does not type one (spec §6.5.4).
    pub fn default_save_extension(self) -> &'static str {
        match self {
            Format::Jpeg => "jpg",
            _ => "png",
        }
    }
}

/// EXIF orientation 1–8 (spec §3.2). `Normal` is 1.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Orientation {
    #[default]
    Normal,
    FlipH,
    Rotate180,
    FlipV,
    Transpose,
    Rotate90,
    Transverse,
    Rotate270,
}

impl Orientation {
    pub fn from_exif(value: u16) -> Orientation {
        match value {
            2 => Orientation::FlipH,
            3 => Orientation::Rotate180,
            4 => Orientation::FlipV,
            5 => Orientation::Transpose,
            6 => Orientation::Rotate90,
            7 => Orientation::Transverse,
            8 => Orientation::Rotate270,
            _ => Orientation::Normal,
        }
    }

    pub fn exif_value(self) -> u16 {
        match self {
            Orientation::Normal => 1,
            Orientation::FlipH => 2,
            Orientation::Rotate180 => 3,
            Orientation::FlipV => 4,
            Orientation::Transpose => 5,
            Orientation::Rotate90 => 6,
            Orientation::Transverse => 7,
            Orientation::Rotate270 => 8,
        }
    }

    /// Orientations 5–8 exchange width and height.
    pub fn swaps_axes(self) -> bool {
        matches!(
            self,
            Orientation::Transpose
                | Orientation::Rotate90
                | Orientation::Transverse
                | Orientation::Rotate270
        )
    }

    pub fn apply_to_size(self, size: Size) -> Size {
        if self.swaps_axes() {
            Size::new(size.h, size.w)
        } else {
            size
        }
    }

    /// Map an *oriented* pixel to the stored source pixel. This is the
    /// coordinate mapping that the pipeline folds into tile / screen maths;
    /// pixels are never copied just to apply Orientation (spec §3.4).
    pub fn map_to_source(self, source: Size, x: i64, y: i64) -> (i64, i64) {
        let w = i64::from(source.w);
        let h = i64::from(source.h);
        match self {
            Orientation::Normal => (x, y),
            Orientation::FlipH => (w - 1 - x, y),
            Orientation::Rotate180 => (w - 1 - x, h - 1 - y),
            Orientation::FlipV => (x, h - 1 - y),
            Orientation::Transpose => (y, x),
            Orientation::Rotate90 => (y, h - 1 - x),
            Orientation::Transverse => (w - 1 - y, h - 1 - x),
            Orientation::Rotate270 => (w - 1 - y, x),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct Size {
    pub w: u32,
    pub h: u32,
}

impl Size {
    pub const fn new(w: u32, h: u32) -> Size {
        Size { w, h }
    }

    pub fn area(self) -> u64 {
        u64::from(self.w) * u64::from(self.h)
    }

    pub fn megapixels(self) -> u64 {
        self.area() / 1_000_000
    }

    pub fn is_empty(self) -> bool {
        self.w == 0 || self.h == 0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub const fn new(x: u32, y: u32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn full(size: Size) -> Rect {
        Rect::new(0, 0, size.w, size.h)
    }

    pub fn right(self) -> u32 {
        self.x.saturating_add(self.w)
    }

    pub fn bottom(self) -> u32 {
        self.y.saturating_add(self.h)
    }

    pub fn area(self) -> u64 {
        u64::from(self.w) * u64::from(self.h)
    }

    pub fn is_empty(self) -> bool {
        self.w == 0 || self.h == 0
    }

    /// True when this rectangle covers exactly the given image.
    pub fn is_full(self, size: Size) -> bool {
        self.x == 0 && self.y == 0 && self.w == size.w && self.h == size.h
    }

    pub fn contains(self, x: i64, y: i64) -> bool {
        x >= i64::from(self.x)
            && y >= i64::from(self.y)
            && x < i64::from(self.right())
            && y < i64::from(self.bottom())
    }

    pub fn intersect(self, other: Rect) -> Option<Rect> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        if x1 <= x0 || y1 <= y0 {
            None
        } else {
            Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
        }
    }

    /// Clamp the rectangle into `size`, shrinking when it is larger (spec §6.4).
    pub fn clamped_to(self, size: Size) -> Rect {
        let w = self.w.clamp(1, size.w.max(1));
        let h = self.h.clamp(1, size.h.max(1));
        let x = self.x.min(size.w.saturating_sub(w));
        let y = self.y.min(size.h.saturating_sub(h));
        Rect::new(x, y, w, h)
    }

    /// Clamp an arbitrary drag rectangle (possibly including negative or
    /// out-of-bounds coordinates) into a non-empty inside-image rectangle.
    pub fn from_drag(size: Size, x0: i64, y0: i64, x1: i64, y1: i64) -> Rect {
        let x0 = x0.clamp(0, i64::from(size.w));
        let y0 = y0.clamp(0, i64::from(size.h));
        let x1 = x1.clamp(0, i64::from(size.w));
        let y1 = y1.clamp(0, i64::from(size.h));
        let x = x0.min(x1) as u32;
        let y = y0.min(y1) as u32;
        let w = (x0 - x1).unsigned_abs().max(1) as u32;
        let h = (y0 - y1).unsigned_abs().max(1) as u32;
        Rect::new(
            x,
            y,
            w.min(size.w.saturating_sub(x).max(1)),
            h.min(size.h.saturating_sub(y).max(1)),
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub struct TileKey {
    pub x: u32,
    pub y: u32,
}

/// Cooperative cancellation for a decode in flight (spec v1.2 §3.2). Checks the
/// same `Generation` the workers already compare, so there is no async runtime
/// and no per-decode channel (ADR-0002).
pub struct Cancel<'a> {
    pub generation: &'a AtomicU64,
    pub expected: Generation,
}

impl Cancel<'_> {
    pub fn cancelled(&self) -> bool {
        self.generation.load(std::sync::atomic::Ordering::SeqCst) != self.expected
    }
}

/// The fields *are* the cache key inputs (spec §3.5).
#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub struct ThumbKey {
    pub path: PathBuf,
    pub px: u32,
    pub mtime: SystemTime,
    pub size: u64,
    pub schema: u32,
}

impl ThumbKey {
    pub const SCHEMA: u32 = 2;
    pub const PX: u32 = 256;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DecodeQuality {
    Fast,
    #[default]
    Full,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Capabilities {
    /// PDF / SVG / JPEG-DCT can render at a requested size.
    pub scalable_render: bool,
    pub animation: bool,
    pub multi_page: bool,
    /// Can Edit / Save As (spec §6.5).
    pub editable: bool,
}

#[derive(Clone, Debug)]
pub struct SourceMeta {
    pub format: Format,
    pub frame_count: u32,
    /// Current page: 0-based; always 0 for sources that are not `multi_page`.
    pub page: u32,
    /// Only populated for Animation sources.
    pub delays: Vec<Duration>,
    pub orientation: Orientation,
    pub icc_profile: Option<Vec<u8>>,
    pub capabilities: Capabilities,
    /// Display-independent source size, stored orientation. The UI needs it for
    /// the status bar and fit maths before the first frame is uploaded.
    pub size: Size,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RenderRequest {
    /// A hint for scalable decoders (`Fast` thumbnails / reduced-IDCT).
    pub max_dimension: Option<u32>,
    pub quality: DecodeQuality,
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// 8-bit RGBA, sRGB, **source orientation** (spec §3.2 invariant 10).
    pub rgba8: Vec<u8>,
    pub orientation: Orientation,
    pub icc_profile: Option<Arc<[u8]>>,
    pub delay: Option<Duration>,
}

impl Frame {
    pub fn size(&self) -> Size {
        Size::new(self.width, self.height)
    }
}

pub trait ImageSource: Send {
    fn meta(&self) -> &SourceMeta;

    /// Size / orientation / ICC of a page before decoding its pixels.
    /// The default answers `meta().clone()` (spec §3.2).
    fn page_meta(&mut self, _index: u32) -> Result<SourceMeta, ViewerError> {
        Ok(self.meta().clone())
    }

    fn frame(&mut self, index: u32, req: &RenderRequest) -> Result<Frame, ViewerError>;

    /// Decode for a view whose long edge is at least `target`. The default
    /// hands `max_dimension` to `frame`, so formats with a scaled decode
    /// (JPEG reduced IDCT) get it for free; stream-capable formats override
    /// this to avoid holding a full-resolution buffer (spec v1.2 §3.2).
    fn frame_scaled(
        &mut self,
        index: u32,
        target: u32,
        cancel: &Cancel<'_>,
    ) -> Result<Frame, ViewerError> {
        let _ = cancel;
        self.frame(
            index,
            &RenderRequest {
                max_dimension: Some(target.max(1)),
                quality: DecodeQuality::Full,
            },
        )
    }

    /// Raw EXIF TIFF block, when the decoder has one. Used by Save As
    /// (spec §6.5.3); it is an additive helper, not part of the required trait.
    fn raw_exif(&self) -> Option<Arc<[u8]>> {
        None
    }

    /// One-shot status-bar warning raised after a successful open (spec §3.6).
    /// Additive helper; non-v1.1 sources answer `None`.
    fn warning(&self) -> Option<&'static str> {
        None
    }
}

#[derive(Clone, Debug, thiserror::Error)]
pub enum ViewerError {
    #[error("{component} unavailable")]
    Unavailable {
        component: &'static str,
        hint: &'static str,
    },
    #[error("unsupported {format:?}: {detail}")]
    Unsupported { format: Format, detail: String },
    #[error("corrupt image: {detail}")]
    Corrupt { detail: String },
    #[error("resource limit {limit} exceeded: {actual}")]
    ResourceLimit { limit: &'static str, actual: u64 },
    #[error("{tool} failed")]
    External {
        tool: &'static str,
        status: Option<i32>,
        stderr_tail: String,
    },
    #[error("io error on {path}: {kind:?}")]
    Io {
        path: PathBuf,
        kind: std::io::ErrorKind,
    },
    #[error("internal error: {detail}")]
    Internal { detail: String },
}

impl ViewerError {
    pub fn io(path: impl Into<PathBuf>, err: &std::io::Error) -> ViewerError {
        ViewerError::Io {
            path: path.into(),
            kind: err.kind(),
        }
    }

    pub fn corrupt(detail: impl Into<String>) -> ViewerError {
        ViewerError::Corrupt {
            detail: detail.into(),
        }
    }

    pub fn internal(detail: impl Into<String>) -> ViewerError {
        ViewerError::Internal {
            detail: detail.into(),
        }
    }

    /// Build-time component missing: this binary was compiled without a feature
    /// (spec §3.6). `hint` is `feature:<name>` for the banner/log.
    pub fn unavailable_build(format: Format, hint: &'static str) -> ViewerError {
        ViewerError::Unavailable {
            component: format.display_name(),
            hint,
        }
    }

    /// Runtime component missing: the tool is not installed (spec §3.6).
    pub fn unavailable_dependency(component: &'static str) -> ViewerError {
        ViewerError::Unavailable {
            component,
            hint: "install",
        }
    }

    /// One-line detail for the log; never contains pixels (spec §5.8).
    pub fn log_line(&self) -> String {
        match self {
            ViewerError::Io { path, kind } => {
                format!("io {:?}: {}", kind, path.display())
            }
            ViewerError::Corrupt { detail } => format!("corrupt: {detail}"),
            ViewerError::Unsupported { format, detail } => {
                format!("unsupported {}: {detail}", format.display_name())
            }
            ViewerError::Unavailable { component, hint } => {
                format!("unavailable: {component} ({hint})")
            }
            ViewerError::ResourceLimit { limit, actual } => {
                format!("resource limit {limit}: {actual}")
            }
            ViewerError::External {
                tool,
                status,
                stderr_tail,
            } => format!("{tool} failed ({status:?}): {stderr_tail}"),
            ViewerError::Internal { detail } => format!("internal: {detail}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ViewRequest {
    /// v1.2: the still pipeline decodes for this view size instead of
    /// downscaling a full-resolution Pyramid (ADR-0009).
    Decode {
        target: Size,
        quality: DecodeQuality,
    },
    Tiles {
        rect: Rect,
        scale: f32,
    },
    /// v1.1: scalable sources (SVG / PDF) render on demand at this pixel size.
    Render {
        target: Size,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub path: PathBuf,
    pub name: String,
    /// `None` means the extension is a known image extension but the magic
    /// bytes do not match: the entry stays visible and is marked ⚠.
    pub format: Option<Format>,
}

#[derive(Clone, Debug)]
pub struct SaveRequest {
    pub target: PathBuf,
    pub encode: EncodeOptions,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EncodeOptions {
    Jpeg,
    Png,
}

impl EncodeOptions {
    pub fn from_path(path: &Path) -> Option<EncodeOptions> {
        match path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref()
        {
            Some("jpg" | "jpeg" | "jpe" | "jfif") => Some(EncodeOptions::Jpeg),
            Some("png" | "apng") => Some(EncodeOptions::Png),
            _ => None,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            EncodeOptions::Jpeg => "jpg",
            EncodeOptions::Png => "png",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    Opened {
        gen: Generation,
        meta: SourceMeta,
    },
    PageChanged {
        gen: Generation,
        meta: SourceMeta,
    },
    DisplayReady {
        gen: Generation,
        pixels: Arc<Vec<u8>>,
        size: Size,
    },
    TileReady {
        gen: Generation,
        key: TileKey,
        pixels: Arc<Vec<u8>>,
    },
    FrameReady {
        gen: Generation,
        index: u32,
        pixels: Arc<Vec<u8>>,
    },
    /// Idle prefetch of a neighbour's fit level (spec §3.3); not the current image.
    PreloadReady {
        gen: Generation,
        path: PathBuf,
        pixels: Arc<Vec<u8>>,
        size: Size,
    },
    ThumbReady {
        gen: Generation,
        key: ThumbKey,
        pixels: Arc<Vec<u8>>,
        size: Size,
    },
    ThumbFailed {
        gen: Generation,
        key: ThumbKey,
        error: ViewerError,
    },
    DirScanned {
        gen: Generation,
        entries: Vec<DirEntry>,
    },
    DirScanFinished {
        gen: Generation,
    },
    Saved {
        gen: Generation,
        path: PathBuf,
    },
    Failed {
        gen: Generation,
        error: ViewerError,
    },
    Warning {
        gen: Generation,
        code: &'static str,
    },
}
