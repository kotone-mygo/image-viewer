//! Background lanes, generation filtering and the public Engine API (spec §3.3–§3.5).

use std::collections::VecDeque;
use std::io::Write;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use crossbeam_channel::{bounded, Receiver, Sender, TrySendError};

use crate::app::perf;
use crate::core::{
    display_size, display_transform, Cancel, DecodeQuality, DirEntry, Edit, Event, Format,
    Generation, ImageSource, Orientation, RenderRequest, SaveRequest, Size, SourceMeta, ThumbKey,
    TileKey, ViewRequest, ViewerError,
};
use crate::decode;
use crate::render::{self, Canvas};
use crate::settings::{self, Paths};

const JOB_CHANNEL: usize = 2;
const EVENT_CHANNEL: usize = 32;
const THUMB_CHANNEL: usize = 64;
const DRAIN_EVENTS: usize = 64;
const DRAIN_BYTES: usize = 16 * 1024 * 1024;
const CACHE_LIMIT: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditState {
    pub source_size: Size,
    pub orientation: Orientation,
    pub edits: Vec<Edit>,
}

#[derive(Clone, Debug)]
struct SaveSnapshot {
    gen: Generation,
    path: PathBuf,
    size: Size,
    orientation: Orientation,
    exif: Option<Arc<[u8]>>,
    icc: Option<Arc<[u8]>>,
}

struct Job {
    gen: Generation,
    kind: JobKind,
}

enum JobKind {
    Open {
        path: PathBuf,
    },
    Page {
        page: u32,
    },
    Display {
        seq: u64,
        view: ViewRequest,
        edits: EditState,
    },
    Frame {
        index: u32,
        edits: EditState,
    },
}

struct ThumbJob {
    gen: Generation,
    key: ThumbKey,
}

struct PrefetchJob {
    gen: Generation,
    path: PathBuf,
    viewport: Size,
}

enum InternalEvent {
    Opened {
        gen: Generation,
        path: PathBuf,
        meta: SourceMeta,
        exif: Option<Arc<[u8]>>,
        icc: Option<Arc<[u8]>>,
    },
    OpenedFailed {
        gen: Generation,
        error: ViewerError,
    },
    PageChanged {
        gen: Generation,
        meta: SourceMeta,
    },
    Failed {
        gen: Generation,
        error: ViewerError,
    },
    DisplayReady {
        gen: Generation,
        seq: u64,
        pixels: Arc<Vec<u8>>,
        size: Size,
    },
    TileReady {
        gen: Generation,
        seq: u64,
        key: TileKey,
        pixels: Arc<Vec<u8>>,
    },
    FrameReady {
        gen: Generation,
        index: u32,
        pixels: Arc<Vec<u8>>,
    },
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
        scan: u64,
        first: bool,
        entries: Vec<DirEntry>,
    },
    DirScanFinished {
        scan: u64,
    },
    DirFailed {
        scan: u64,
        path: PathBuf,
        kind: std::io::ErrorKind,
    },
    Saved {
        gen: Generation,
        path: PathBuf,
    },
    SaveFailed {
        gen: Generation,
        error: ViewerError,
    },
    Warning {
        gen: Generation,
        code: &'static str,
    },
}

/// Event sender plus a wake-up hook so the UI is repainted when a worker
/// finishes even while the window is otherwise idle.
type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
struct EventSink {
    tx: Sender<InternalEvent>,
    wake: Arc<Mutex<Option<Wake>>>,
}

impl EventSink {
    fn new(tx: Sender<InternalEvent>) -> EventSink {
        EventSink {
            tx,
            wake: Arc::new(Mutex::new(None)),
        }
    }

    fn send(&self, event: InternalEvent) {
        let _ = self.tx.send(event);
        if let Some(wake) = self.wake.lock().ok().and_then(|w| w.clone()) {
            wake();
        }
    }
}

pub struct Engine {
    paths: Paths,
    jobs: Sender<Job>,
    events: Receiver<InternalEvent>,
    event_tx: EventSink,
    thumbs: Sender<ThumbJob>,
    prefetch: Sender<PrefetchJob>,
    gen: Arc<AtomicU64>,
    max_texture: Arc<AtomicU64>,
    view_seq: Mutex<u64>,
    scan_seq: Arc<AtomicU64>,
    /// Mirror of the decode lane's pixel usage, read by the prefetch and save
    /// workers so their allocations count against the same 512 MB budget
    /// (spec v1.2 §3.5).
    budget: Arc<AtomicUsize>,
    show_hidden: Arc<AtomicBool>,
    pending_open: Arc<Mutex<Option<(Generation, PathBuf)>>>,
    pending_page: Arc<Mutex<Option<(Generation, u32)>>>,
    active_meta: Arc<Mutex<Option<SourceMeta>>>,
    edits: Arc<Mutex<EditState>>,
    save_snapshot: Arc<Mutex<Option<SaveSnapshot>>>,
}

impl Engine {
    pub fn new(paths: Paths) -> Engine {
        perf::init_from_env();
        let (jobs_tx, jobs_rx) = bounded::<Job>(JOB_CHANNEL);
        let (events_tx, events_rx) = bounded::<InternalEvent>(EVENT_CHANNEL);
        let events_tx = EventSink::new(events_tx);
        let (thumbs_tx, thumbs_rx) = bounded::<ThumbJob>(THUMB_CHANNEL);
        let (prefetch_tx, prefetch_rx) = bounded::<PrefetchJob>(2);
        let gen = Arc::new(AtomicU64::new(0));
        let max_texture = Arc::new(AtomicU64::new(8192));
        let prepared: Arc<Mutex<VecDeque<Prepared>>> = Arc::new(Mutex::new(VecDeque::new()));
        let budget = Arc::new(AtomicUsize::new(0));
        let view_seq = Mutex::new(0);
        let scan_seq = Arc::new(AtomicU64::new(1));
        let show_hidden = Arc::new(AtomicBool::new(false));
        let pending_open = Arc::new(Mutex::new(None));
        let pending_page = Arc::new(Mutex::new(None));
        let active_meta = Arc::new(Mutex::new(None));
        let edits = Arc::new(Mutex::new(EditState::default()));
        let save_snapshot = Arc::new(Mutex::new(None));

        {
            let events = events_tx.clone();
            let gen = gen.clone();
            let pending_open = pending_open.clone();
            let pending_page = pending_page.clone();
            let active_meta = active_meta.clone();
            let jobs_rx = jobs_rx;
            let max_texture = max_texture.clone();
            let prepared = prepared.clone();
            let budget = budget.clone();
            std::thread::Builder::new()
                .name("decode-lane".to_owned())
                .spawn(move || {
                    decode_lane(
                        jobs_rx,
                        events,
                        gen,
                        pending_open,
                        pending_page,
                        active_meta,
                        max_texture,
                        prepared,
                        budget.clone(),
                    );
                })
                .expect("spawn decode lane");
        }
        for n in 0..2 {
            let rx = thumbs_rx.clone();
            let events = events_tx.clone();
            let gen = gen.clone();
            let paths = paths.clone();
            std::thread::Builder::new()
                .name(format!("thumb-lane-{n}"))
                .spawn(move || {
                    thumb_lane(rx, events, paths, gen);
                })
                .expect("spawn thumbnail lane");
        }
        {
            let events = events_tx.clone();
            let gen = gen.clone();
            let prepared = prepared.clone();
            let budget = budget.clone();
            std::thread::Builder::new()
                .name("prefetch-lane".to_owned())
                .spawn(move || prefetch_lane(prefetch_rx, events, gen, prepared, budget))
                .expect("spawn prefetch lane");
        }
        {
            let paths = paths.clone();
            let _ = std::thread::Builder::new()
                .name("thumb-gc".to_owned())
                .spawn(move || gc_cache(&paths));
        }

        Engine {
            paths,
            jobs: jobs_tx,
            events: events_rx,
            event_tx: events_tx,
            thumbs: thumbs_tx,
            prefetch: prefetch_tx,
            gen,
            max_texture,
            view_seq,
            scan_seq,
            budget,
            show_hidden,
            pending_open,
            pending_page,
            active_meta,
            edits,
            save_snapshot,
        }
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn current_gen(&self) -> Generation {
        self.gen.load(Ordering::SeqCst)
    }

    /// Bump the generation, clear per-image state and queue the open job.
    pub fn open(&self, path: PathBuf) -> Generation {
        let gen = self.gen.fetch_add(1, Ordering::SeqCst) + 1;
        // An open cancels an in-flight poppler child of the current PDF (either
        // page/pixel work or a thumbnail). Non-PDF images have no child.
        if self.current_format() == Some(Format::Pdf) {
            decode::bump_cancel();
        }
        *self.view_seq.lock().unwrap() = 0;
        *self.edits.lock().unwrap() = EditState::default();
        *self.save_snapshot.lock().unwrap() = None;
        *self.active_meta.lock().unwrap() = None;
        *self.pending_page.lock().unwrap() = None;
        *self.pending_open.lock().unwrap() = Some((gen, path.clone()));
        let _ = self.jobs.try_send(Job {
            gen,
            kind: JobKind::Open { path },
        });
        gen
    }

    /// Switch page: validate, bump the generation and let the Decode lane
    /// resolve `page_meta` before sending `PageChanged` (spec §3.3).
    pub fn request_page(&self, gen: Generation, page: u32) -> Generation {
        if gen == 0 || gen != self.current_gen() {
            return self.current_gen();
        }
        let meta = self.active_meta.lock().unwrap().clone();
        let Some(meta) = meta else {
            return gen;
        };
        if page >= meta.frame_count || !meta.capabilities.multi_page {
            self.event_tx.send(InternalEvent::Failed {
                gen,
                error: ViewerError::internal(format!(
                    "page {page} out of range ({} pages)",
                    meta.frame_count
                )),
            });
            return gen;
        }
        let new_gen = self.gen.fetch_add(1, Ordering::SeqCst) + 1;
        if meta.format == Format::Pdf {
            decode::bump_cancel();
        }
        *self.view_seq.lock().unwrap() = 0;
        *self.pending_page.lock().unwrap() = Some((new_gen, page));
        let _ = self.jobs.try_send(Job {
            gen: new_gen,
            kind: JobKind::Page { page },
        });
        new_gen
    }

    fn current_format(&self) -> Option<Format> {
        self.active_meta
            .lock()
            .unwrap()
            .as_ref()
            .map(|meta| meta.format)
    }

    pub fn set_show_hidden(&self, show: bool) {
        self.show_hidden.store(show, Ordering::SeqCst);
    }

    /// Adapter `max_texture_dimension_2d`; scalable renders above it are split
    /// into 512² tiles (spec §3.4).
    pub fn set_max_texture(&self, limit: u32) {
        self.max_texture
            .store(u64::from(limit).max(1), Ordering::SeqCst);
    }

    /// Cancel any in-flight external tool before the process exits (v1 §3.7).
    pub fn shutdown(&self) {
        decode::bump_cancel();
    }

    /// Scan a directory, invalidating any older scan (spec §3.3).
    pub fn open_dir(&self, path: PathBuf) -> Generation {
        let scan = self.scan_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let events = self.events_sender();
        let scan_seq = self.scan_seq.clone();
        let hidden = self.show_hidden.load(Ordering::SeqCst);
        std::thread::Builder::new()
            .name(format!("scan-{scan}"))
            .spawn(move || scan_dir(path, scan, hidden, scan_seq, events))
            .expect("spawn scan worker");
        scan
    }

    /// Clone of the event sender, used by the scan and save workers.
    fn events_sender(&self) -> EventSink {
        self.event_tx.clone()
    }

    /// Install the UI wake-up hook (called from worker lanes after sending).
    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self.event_tx.wake.lock().unwrap() = Some(Arc::new(wake));
    }

    pub fn set_edits(&self, gen: Generation, edits: Vec<Edit>) {
        if self.current_gen() != gen {
            return;
        }
        self.edits.lock().unwrap().edits = edits;
    }

    /// Reset the edit baseline for a page change: the next page has its own
    /// size / orientation and no history (spec §3.3).
    pub fn reset_edits(&self, gen: Generation, size: Size, orientation: Orientation) {
        if self.current_gen() != gen {
            return;
        }
        *self.edits.lock().unwrap() = EditState {
            source_size: size,
            orientation,
            edits: Vec::new(),
        };
    }

    pub fn request_view(&self, gen: Generation, view: ViewRequest) {
        if gen == 0 || gen != self.current_gen() {
            return;
        }
        let edits = self.edits.lock().unwrap().clone();
        let mut seq = self.view_seq.lock().unwrap();
        let next = *seq + 1;
        match self.jobs.try_send(Job {
            gen,
            kind: JobKind::Display {
                seq: next,
                view,
                edits,
            },
        }) {
            Ok(()) => *seq = next,
            Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Disconnected(_)) => {}
        }
    }

    pub fn request_frame(&self, gen: Generation, index: u32) {
        let _ = self.try_request_frame(gen, index);
    }

    /// Returns false when the bounded job channel is full (the caller retries).
    pub fn try_request_frame(&self, gen: Generation, index: u32) -> bool {
        if gen == 0 || gen != self.current_gen() {
            return false;
        }
        let edits = self.edits.lock().unwrap().clone();
        self.jobs
            .try_send(Job {
                gen,
                kind: JobKind::Frame { index, edits },
            })
            .is_ok()
    }

    /// Queue an idle fit-level prefetch for a neighbouring file (spec §3.3).
    pub fn try_prefetch(&self, gen: Generation, path: PathBuf, viewport: Size) -> bool {
        if gen == 0 || gen != self.current_gen() {
            return false;
        }
        self.prefetch
            .try_send(PrefetchJob {
                gen,
                path,
                viewport,
            })
            .is_ok()
    }

    pub fn request_thumbnail(&self, gen: Generation, key: ThumbKey) {
        if gen == 0 || gen != self.current_gen() {
            return;
        }
        match self.thumbs.try_send(ThumbJob { gen, key }) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Disconnected(_)) => {}
        }
    }

    pub fn save(&self, gen: Generation, req: SaveRequest) {
        if gen == 0 || gen != self.current_gen() {
            return;
        }
        let snapshot = self.save_snapshot.lock().unwrap().clone();
        let Some(snapshot) = snapshot else {
            return;
        };
        if snapshot.gen != gen {
            return;
        }
        let state = self.edits.lock().unwrap().clone();
        let events = self.events_sender();
        let gen_now = self.gen.clone();
        let events_for_failure = events.clone();
        let budget = self.budget.clone();
        std::thread::Builder::new()
            .name("save-worker".to_owned())
            .spawn(move || {
                if gen_now.load(Ordering::SeqCst) != gen {
                    return;
                }
                let bytes = snapshot.size.area() * 4;
                if budget.load(Ordering::SeqCst).saturating_add(bytes as usize)
                    > render::DECODED_BUDGET
                {
                    events_for_failure.send(InternalEvent::SaveFailed {
                        gen,
                        error: ViewerError::ResourceLimit {
                            limit: "512 MB decoded pixels",
                            actual: bytes,
                        },
                    });
                    return;
                }
                match save_image(&snapshot, &state, &req) {
                    Ok(()) => {
                        if gen_now.load(Ordering::SeqCst) == gen {
                            events.send(InternalEvent::Saved {
                                gen,
                                path: req.target,
                            });
                        }
                    }
                    Err(error) => {
                        tracing::error!("save failed: {}", error.log_line());
                        events_for_failure.send(InternalEvent::SaveFailed { gen, error });
                    }
                }
            })
            .expect("spawn save worker");
    }

    /// Drain up to 64 events / 16 MB per UI frame (spec §3.3).
    pub fn poll(&self) -> Vec<Event> {
        let mut out = Vec::new();
        let mut bytes = 0usize;
        let now_gen = self.current_gen();
        let latest_seq = *self.view_seq.lock().unwrap();
        let scan = self.scan_seq.load(Ordering::SeqCst);
        while out.len() < DRAIN_EVENTS && bytes < DRAIN_BYTES {
            let Ok(event) = self.events.try_recv() else {
                break;
            };
            match event {
                InternalEvent::Opened {
                    gen,
                    path,
                    meta,
                    exif,
                    icc,
                } => {
                    if gen != now_gen {
                        continue;
                    }
                    {
                        let mut edits = self.edits.lock().unwrap();
                        *edits = EditState {
                            source_size: meta.size,
                            orientation: meta.orientation,
                            edits: Vec::new(),
                        };
                    }
                    *self.save_snapshot.lock().unwrap() = Some(SaveSnapshot {
                        gen,
                        path,
                        size: meta.size,
                        orientation: meta.orientation,
                        exif,
                        icc,
                    });
                    out.push(Event::Opened { gen, meta });
                }
                InternalEvent::Failed { gen, error } => {
                    if gen != now_gen {
                        continue;
                    }
                    tracing::warn!("decode failed: {}", error.log_line());
                    out.push(Event::Failed { gen, error });
                }
                InternalEvent::OpenedFailed { gen, error } => {
                    if gen != now_gen {
                        continue;
                    }
                    tracing::warn!("open failed: {}", error.log_line());
                    out.push(Event::Failed { gen, error });
                }
                InternalEvent::DisplayReady {
                    gen,
                    seq,
                    pixels,
                    size,
                } => {
                    if gen != now_gen || seq != latest_seq {
                        continue;
                    }
                    bytes += pixels.len();
                    out.push(Event::DisplayReady { gen, pixels, size });
                }
                InternalEvent::PageChanged { gen, meta } => {
                    if gen != now_gen {
                        continue;
                    }
                    *self.active_meta.lock().unwrap() = Some(meta.clone());
                    out.push(Event::PageChanged { gen, meta });
                }
                InternalEvent::TileReady {
                    gen,
                    seq,
                    key,
                    pixels,
                } => {
                    if gen != now_gen || seq != latest_seq {
                        continue;
                    }
                    bytes += pixels.len();
                    out.push(Event::TileReady { gen, key, pixels });
                }
                InternalEvent::PreloadReady {
                    gen,
                    path,
                    pixels,
                    size,
                } => {
                    if gen != now_gen {
                        continue;
                    }
                    bytes += pixels.len();
                    out.push(Event::PreloadReady {
                        gen,
                        path,
                        pixels,
                        size,
                    });
                }
                InternalEvent::FrameReady { gen, index, pixels } => {
                    if gen != now_gen {
                        continue;
                    }
                    bytes += pixels.len();
                    out.push(Event::FrameReady { gen, index, pixels });
                }
                InternalEvent::ThumbReady {
                    gen,
                    key,
                    pixels,
                    size,
                } => {
                    if gen != now_gen {
                        continue;
                    }
                    bytes += pixels.len();
                    out.push(Event::ThumbReady {
                        gen,
                        key,
                        pixels,
                        size,
                    });
                }
                InternalEvent::ThumbFailed { gen, key, error } => {
                    if gen != now_gen {
                        continue;
                    }
                    out.push(Event::ThumbFailed { gen, key, error });
                }
                InternalEvent::DirScanned {
                    scan: event_scan,
                    first,
                    entries,
                } => {
                    if event_scan != scan {
                        continue;
                    }
                    if first {
                        out.push(Event::DirScanned {
                            gen: now_gen,
                            entries: Vec::new(),
                        });
                    }
                    out.push(Event::DirScanned {
                        gen: now_gen,
                        entries,
                    });
                }
                InternalEvent::DirScanFinished { scan: event_scan } => {
                    if event_scan == scan {
                        out.push(Event::DirScanFinished { gen: now_gen });
                    }
                }
                InternalEvent::DirFailed {
                    scan: event_scan,
                    path,
                    kind,
                } => {
                    if event_scan == scan {
                        out.push(Event::Failed {
                            gen: now_gen,
                            error: ViewerError::Io { path, kind },
                        });
                    }
                }
                InternalEvent::Saved { gen, path } => {
                    if gen == now_gen {
                        out.push(Event::Saved { gen, path });
                    }
                }
                InternalEvent::SaveFailed { gen, error } => {
                    if gen == now_gen {
                        out.push(Event::Failed { gen, error });
                    }
                }
                InternalEvent::Warning { gen, code } => {
                    if gen == now_gen {
                        out.push(Event::Warning { gen, code });
                    }
                }
            }
        }
        out
    }
}

// ------------------------------------------------------------------ decode lane

struct Active {
    gen: Generation,
    path: PathBuf,
    /// Time from `Engine::open` to the metadata event, when perf is enabled.
    open_ms: u64,
    source: Box<dyn ImageSource>,
    meta: SourceMeta,
    page: u32,
    /// Decoded view renders, newest last; at most two (spec v1.2 §3.4).
    views: VecDeque<ViewRender>,
    /// Full-resolution canvas for Actual Size / tiles; decoded on demand.
    detail: Option<Canvas>,
    /// Edits the cached views were rendered with; a mismatch invalidates them.
    last_edits: EditState,
    renders: VecDeque<ScalableRender>,
    max_texture: u64,
    current_frame: u32,
    last_target: Size,
    last_view: Option<ViewRequest>,
}

/// One display-ready render: pixels already at `target` and already upright.
#[derive(Clone)]
struct ViewRender {
    target: Size,
    pixels: Arc<Vec<u8>>,
}

/// A neighbour's fit render, adopted on open when the file has not changed
/// (spec v1.2 §3.3).
#[derive(Clone)]
struct Prepared {
    path: PathBuf,
    mtime: SystemTime,
    size: u64,
    view: ViewRender,
}

/// One cached scalable render: the requested target, the actual decoded size
/// (the decoder may clamp) and the pixels (spec §3.7).
struct ScalableRender {
    requested: Size,
    actual: Size,
    pixels: Arc<Vec<u8>>,
}

#[allow(clippy::too_many_arguments)]
fn decode_lane(
    jobs: Receiver<Job>,
    events: EventSink,
    gen: Arc<AtomicU64>,
    pending_open: Arc<Mutex<Option<(Generation, PathBuf)>>>,
    pending_page: Arc<Mutex<Option<(Generation, u32)>>>,
    active_meta: Arc<Mutex<Option<SourceMeta>>>,
    max_texture: Arc<AtomicU64>,
    prepared: Arc<Mutex<VecDeque<Prepared>>>,
    budget: Arc<AtomicUsize>,
) {
    let pool = match std::thread::available_parallelism() {
        Ok(n) => n.get().saturating_sub(2).max(1),
        Err(_) => 2,
    };
    let rayon_pool = rayon::ThreadPoolBuilder::new()
        .num_threads(pool)
        .build()
        .ok();

    let mut active: Option<Active> = None;
    loop {
        // Publish the current pixel usage for the other workers.
        if let Some(image) = &active {
            budget.store(held_pixels(image, &prepared), Ordering::SeqCst);
        }
        if let Some((g, path)) = take_pending(&pending_open, gen.load(Ordering::SeqCst)) {
            active = open_image(
                g,
                path,
                &events,
                &gen,
                &active_meta,
                max_texture.load(Ordering::SeqCst),
                &prepared,
            );
        }
        if let Some((g, page)) = take_pending_page(&pending_page, gen.load(Ordering::SeqCst)) {
            if let Some(image) = active.as_mut() {
                change_page(image, g, page, &events, &active_meta);
            }
        }
        let Ok(job) = jobs.recv() else {
            return;
        };
        if let Some((g, path)) = take_pending(&pending_open, gen.load(Ordering::SeqCst)) {
            active = open_image(
                g,
                path,
                &events,
                &gen,
                &active_meta,
                max_texture.load(Ordering::SeqCst),
                &prepared,
            );
            if job.gen != g {
                continue;
            }
        }
        if let Some((g, page)) = take_pending_page(&pending_page, gen.load(Ordering::SeqCst)) {
            if let Some(image) = active.as_mut() {
                change_page(image, g, page, &events, &active_meta);
            }
            if job.gen != g {
                continue;
            }
        }
        if job.gen != gen.load(Ordering::SeqCst) {
            continue;
        }
        match job.kind {
            JobKind::Open { path } => {
                if active.as_ref().map(|a| a.gen) != Some(job.gen) {
                    active = open_image(
                        job.gen,
                        path,
                        &events,
                        &gen,
                        &active_meta,
                        max_texture.load(Ordering::SeqCst),
                        &prepared,
                    );
                }
            }
            JobKind::Page { page } => {
                let Some(image) = active.as_mut() else {
                    continue;
                };
                change_page(image, job.gen, page, &events, &active_meta);
            }
            JobKind::Display { seq, view, edits } => {
                let Some(image) = active.as_mut() else {
                    continue;
                };
                render_view(
                    image,
                    seq,
                    view,
                    &edits,
                    &events,
                    &gen,
                    &rayon_pool,
                    &prepared,
                );
            }
            JobKind::Frame { index, edits } => {
                let Some(image) = active.as_mut() else {
                    continue;
                };
                render_frame(image, index, &edits, &events, &gen, &rayon_pool);
            }
        }
    }
}

fn take_pending_page(
    pending: &Mutex<Option<(Generation, u32)>>,
    current: Generation,
) -> Option<(Generation, u32)> {
    let mut slot = pending.lock().unwrap();
    match slot.as_ref() {
        Some((g, _)) if *g == current => slot.take(),
        _ => None,
    }
}

fn take_pending(
    pending: &Mutex<Option<(Generation, PathBuf)>>,
    current: Generation,
) -> Option<(Generation, PathBuf)> {
    let mut slot = pending.lock().unwrap();
    match slot.as_ref() {
        Some((g, _)) if *g == current => slot.take(),
        _ => None,
    }
}

fn open_image(
    gen_at_open: Generation,
    path: PathBuf,
    events: &EventSink,
    gen: &AtomicU64,
    active_meta: &Mutex<Option<SourceMeta>>,
    max_texture: u64,
    prepared: &Arc<Mutex<VecDeque<Prepared>>>,
) -> Option<Active> {
    if gen.load(Ordering::SeqCst) != gen_at_open {
        return None;
    }
    perf::note_open();
    let started = Instant::now();
    // v1.2: opening resolves metadata only; pixels come from the first
    // `ViewRequest::Decode` at the size the window actually needs (ADR-0009).
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let (mut source, metadata) = decode::open_source(&path)?;
        let mut meta = source.meta().clone();
        if meta.capabilities.scalable_render {
            if let Ok(page_meta) = source.page_meta(0) {
                meta = page_meta;
            }
        }
        Ok::<_, ViewerError>((source, metadata, meta))
    }));
    let (source, _metadata, mut meta) = match result {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => {
            tracing::warn!(path = %path.display(), "open failed: {}", error.log_line());
            if gen.load(Ordering::SeqCst) == gen_at_open {
                events.send(InternalEvent::OpenedFailed {
                    gen: gen_at_open,
                    error,
                });
            }
            return None;
        }
        Err(_) => {
            let error = ViewerError::internal("decoder panicked");
            tracing::error!(path = %path.display(), "{}", error.log_line());
            if gen.load(Ordering::SeqCst) == gen_at_open {
                events.send(InternalEvent::OpenedFailed {
                    gen: gen_at_open,
                    error,
                });
            }
            return None;
        }
    };
    if gen.load(Ordering::SeqCst) != gen_at_open {
        return None;
    }
    let warning = source.warning();
    let icc = meta
        .icc_profile
        .clone()
        .map(|v| Arc::from(v.into_boxed_slice()));
    meta.page = 0;
    *active_meta.lock().unwrap() = Some(meta.clone());
    tracing::info!(
        path = %path.display(),
        format = meta.format.display_name(),
        width = meta.size.w,
        height = meta.size.h,
        frames = meta.frame_count,
        "opened"
    );
    events.send(InternalEvent::Opened {
        gen: gen_at_open,
        path: path.clone(),
        meta: meta.clone(),
        exif: source.raw_exif(),
        icc,
    });
    if let Some(code) = warning {
        events.send(InternalEvent::Warning {
            gen: gen_at_open,
            code,
        });
    }
    // Adopt a neighbour's prepared render when it still matches the file.
    let mut views = VecDeque::new();
    if let Ok(file) = std::fs::metadata(&path) {
        if let Ok(mtime) = file.modified() {
            if let Ok(mut cache) = prepared.lock() {
                if let Some(pos) = cache.iter().position(|item| {
                    item.path == path && item.mtime == mtime && item.size == file.len()
                }) {
                    if let Some(item) = cache.remove(pos) {
                        views.push_back(item.view);
                    }
                }
            }
        }
    }
    let target = cap_size(meta.size, 4096);
    Some(Active {
        gen: gen_at_open,
        path,
        open_ms: started.elapsed().as_millis() as u64,
        source,
        meta: meta.clone(),
        page: 0,
        views,
        detail: None,
        last_edits: EditState {
            source_size: meta.size,
            orientation: meta.orientation,
            edits: Vec::new(),
        },
        renders: VecDeque::new(),
        max_texture,
        current_frame: 0,
        last_target: target,
        last_view: None,
    })
}

fn cap_size(size: Size, max: u32) -> Size {
    let long = size.w.max(size.h);
    if long <= max {
        return size;
    }
    let scale = max as f32 / long as f32;
    Size::new(
        ((size.w as f32 * scale).round() as u32).max(1),
        ((size.h as f32 * scale).round() as u32).max(1),
    )
}

/// Switch the active page: resolve its metadata, drop the old page's pyramid
/// and publish `PageChanged`. Pixel decode stays lazy (spec §3.3).
fn change_page(
    image: &mut Active,
    gen_at_page: Generation,
    page: u32,
    events: &EventSink,
    active_meta: &Mutex<Option<SourceMeta>>,
) {
    if image.page == page && image.gen == gen_at_page {
        return;
    }
    // Adopt the new generation before resolving metadata so a page_meta
    // failure is reported against the generation the UI already switched to.
    image.gen = gen_at_page;
    if page >= image.meta.frame_count {
        events.send(InternalEvent::Failed {
            gen: image.gen,
            error: ViewerError::internal(format!("page {page} out of range")),
        });
        return;
    }
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| image.source.page_meta(page)));
    let mut meta = match result {
        Ok(Ok(meta)) => meta,
        Ok(Err(error)) => {
            events.send(InternalEvent::Failed {
                gen: image.gen,
                error,
            });
            return;
        }
        Err(_) => {
            events.send(InternalEvent::Failed {
                gen: image.gen,
                error: ViewerError::internal("decoder panicked in page_meta"),
            });
            return;
        }
    };
    meta.page = page;
    if meta.frame_count == 0 {
        meta.frame_count = image.meta.frame_count;
    }
    image.page = page;
    image.meta = meta.clone();
    image.views.clear();
    image.detail = None;
    image.last_view = None;
    image.renders.clear();
    image.current_frame = 0;
    image.last_view = None;
    tracing::info!(
        page = page + 1,
        pages = meta.frame_count,
        format = meta.format.display_name(),
        "page changed"
    );
    *active_meta.lock().unwrap() = Some(meta.clone());
    events.send(InternalEvent::PageChanged {
        gen: gen_at_page,
        meta,
    });
}

/// Decode the current page's pixels and build level 0 on first use.
fn ensure_detail(
    image: &mut Active,
    gen: &AtomicU64,
    prepared: &Mutex<VecDeque<Prepared>>,
) -> Result<(), ViewerError> {
    if image.detail.is_some() {
        return Ok(());
    }
    let bytes = image.meta.size.area() * 4;
    make_room(image, prepared, bytes as usize);
    if held_pixels(image, prepared).saturating_add(bytes as usize) > render::DECODED_BUDGET {
        return Err(ViewerError::ResourceLimit {
            limit: "512 MB decoded pixels",
            actual: bytes,
        });
    }
    let page = image.page;
    let request = RenderRequest {
        max_dimension: None,
        quality: DecodeQuality::Full,
    };
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| image.source.frame(page, &request)));
    if gen.load(Ordering::SeqCst) != image.gen {
        return Ok(());
    }
    let frame = match result {
        Ok(Ok(frame)) => frame,
        Ok(Err(error)) => return Err(error),
        Err(_) => return Err(ViewerError::internal("decoder panicked")),
    };
    if frame.size() != image.meta.size {
        return Err(ViewerError::corrupt(format!(
            "page frame size changed from {}x{} to {}x{}",
            image.meta.size.w, image.meta.size.h, frame.width, frame.height
        )));
    }
    image.detail = Some(Canvas::new(frame.size(), Arc::new(frame.rgba8)));
    image.current_frame = 0;
    Ok(())
}

/// Bytes currently held by the engine's pixel caches (spec v1.2 §3.5).
fn held_pixels(image: &Active, prepared: &Mutex<VecDeque<Prepared>>) -> usize {
    let views: usize = image.views.iter().map(|view| view.pixels.len()).sum();
    let detail = image
        .detail
        .as_ref()
        .map(|canvas| canvas.data.len())
        .unwrap_or(0);
    let renders: usize = image.renders.iter().map(|r| r.pixels.len()).sum();
    let neighbours: usize = prepared
        .lock()
        .map(|cache| cache.iter().map(|item| item.view.pixels.len()).sum())
        .unwrap_or(0);
    views + detail + renders + neighbours
}

/// Evict down to the per-process budget in the order the spec names: previous
/// view renders first, then prepared neighbours (spec v1.2 §3.4 step 10).
fn make_room(image: &mut Active, prepared: &Mutex<VecDeque<Prepared>>, want: usize) {
    let budget = render::DECODED_BUDGET;
    while held_pixels(image, prepared).saturating_add(want) > budget {
        if image.views.len() > 1 {
            image.views.pop_front();
            continue;
        }
        let evicted = prepared
            .lock()
            .map(|mut cache| cache.pop_front().is_some())
            .unwrap_or(false);
        if !evicted {
            break;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_view(
    image: &mut Active,
    seq: u64,
    view: ViewRequest,
    edits: &EditState,
    events: &EventSink,
    gen: &AtomicU64,
    pool: &Option<rayon::ThreadPool>,
    prepared: &Mutex<VecDeque<Prepared>>,
) {
    if edits.source_size != image.meta.size || edits.source_size.is_empty() {
        return;
    }
    let display = display_size(image.meta.size, image.meta.orientation, &edits.edits);
    let transform = display_transform(image.meta.size, image.meta.orientation, &edits.edits);
    if image.last_edits != *edits {
        image.views.clear();
        image.last_edits = edits.clone();
    }
    match view {
        ViewRequest::Decode { target, .. } => {
            image.last_target = target;
            image.last_view = Some(view);
            if let Some(hit) = image
                .views
                .iter()
                .find(|item| item.target == target)
                .cloned()
            {
                events.send(InternalEvent::DisplayReady {
                    gen: image.gen,
                    seq,
                    pixels: hit.pixels,
                    size: hit.target,
                });
                return;
            }
            if display.is_empty() || target.is_empty() {
                return;
            }
            // Never ask a raster decoder for more than the image's display
            // size; the GPU handles the ≤16× upscale (spec v1.2 §3.4).
            let long = target.w.max(target.h).min(display.w.max(display.h)).max(1);
            let page = image.page;
            let decode_started = Instant::now();
            // Reserve room before allocating a new view render.
            make_room(image, prepared, target.area() as usize * 4);
            let cancel = Cancel {
                generation: gen,
                expected: image.gen,
            };
            let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
                image.source.frame_scaled(page, long, &cancel)
            }));
            let frame = match result {
                Ok(Ok(frame)) => frame,
                Ok(Err(error)) => {
                    events.send(InternalEvent::Failed {
                        gen: image.gen,
                        error,
                    });
                    return;
                }
                Err(_) => {
                    events.send(InternalEvent::Failed {
                        gen: image.gen,
                        error: ViewerError::internal("decoder panicked"),
                    });
                    return;
                }
            };
            if gen.load(Ordering::SeqCst) != image.gen {
                return;
            }
            if frame.width > long.saturating_mul(2) || frame.height > long.saturating_mul(2) {
                tracing::warn!(
                    width = frame.width,
                    height = frame.height,
                    target = long,
                    "decoder ignored max_dimension; view render will be downscaled"
                );
            }
            let decode_ms = decode_started.elapsed().as_millis() as u64;
            let fit_started = Instant::now();
            let canvas = Canvas::new(frame.size(), Arc::new(frame.rgba8));
            let result = match pool {
                Some(pool) => pool.install(|| {
                    render::fit_pixels(&canvas, image.meta.size, display, transform, target)
                }),
                None => render::fit_pixels(&canvas, image.meta.size, display, transform, target),
            };
            match result {
                Ok(pixels) if gen.load(Ordering::SeqCst) == image.gen => {
                    let pixels = Arc::new(pixels);
                    image.views.push_back(ViewRender {
                        target,
                        pixels: pixels.clone(),
                    });
                    while image.views.len() > 2
                        || (image.views.len() > 1
                            && image
                                .views
                                .iter()
                                .map(|item| item.pixels.len())
                                .sum::<usize>()
                                > render::DECODED_BUDGET)
                    {
                        image.views.pop_front();
                    }
                    events.send(InternalEvent::DisplayReady {
                        gen: image.gen,
                        seq,
                        pixels,
                        size: target,
                    });
                    if perf::enabled() {
                        let fit_ms = fit_started.elapsed().as_millis() as u64;
                        let (opens, stats, writes) = perf::take_counters();
                        tracing::info!(
                            target: "perf",
                            path = %image.path.display(),
                            width = image.meta.size.w,
                            height = image.meta.size.h,
                            target_w = target.w,
                            target_h = target.h,
                            open_ms = image.open_ms,
                            decode_ms,
                            fit_ms,
                            opens,
                            stats,
                            writes,
                            "perf"
                        );
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    events.send(InternalEvent::Failed {
                        gen: image.gen,
                        error,
                    });
                }
            }
        }
        ViewRequest::Tiles { rect, scale } => {
            image.last_view = Some(view);
            if let Err(error) = ensure_detail(image, gen, prepared) {
                if gen.load(Ordering::SeqCst) == image.gen {
                    events.send(InternalEvent::Failed {
                        gen: image.gen,
                        error,
                    });
                }
                return;
            }
            let Some(canvas) = image.detail.clone() else {
                return;
            };
            let keys = render::visible_tile_keys(display, rect);
            let nearest = scale >= 1.0;
            for key in keys {
                if gen.load(Ordering::SeqCst) != image.gen {
                    return;
                }
                let (pixels, _size) =
                    render::tile_pixels(&canvas, image.meta.size, display, transform, key, nearest);
                events.send(InternalEvent::TileReady {
                    gen: image.gen,
                    seq,
                    key,
                    pixels: Arc::new(pixels),
                });
            }
        }
        ViewRequest::Render { target } => {
            image.last_target = target;
            image.last_view = Some(view);
            if let Some(cached) = image
                .renders
                .iter()
                .find(|cached| cached.requested == target)
            {
                send_scalable_frame(
                    image,
                    seq,
                    cached.actual,
                    cached.pixels.clone(),
                    events,
                    gen,
                );
                return;
            }
            let request = RenderRequest {
                max_dimension: Some(target.w.max(target.h)),
                quality: DecodeQuality::Full,
            };
            let page = image.page;
            let result =
                std::panic::catch_unwind(AssertUnwindSafe(|| image.source.frame(page, &request)));
            let frame = match result {
                Ok(Ok(frame)) => frame,
                Ok(Err(error)) => {
                    events.send(InternalEvent::Failed {
                        gen: image.gen,
                        error,
                    });
                    return;
                }
                Err(_) => {
                    events.send(InternalEvent::Failed {
                        gen: image.gen,
                        error: ViewerError::internal("decoder panicked"),
                    });
                    return;
                }
            };
            if gen.load(Ordering::SeqCst) != image.gen {
                return;
            }
            let size = frame.size();
            if size.is_empty() {
                events.send(InternalEvent::Failed {
                    gen: image.gen,
                    error: ViewerError::corrupt("scalable render returned no pixels"),
                });
                return;
            }
            let pixels = Arc::new(frame.rgba8);
            image.renders.push_back(ScalableRender {
                requested: target,
                actual: size,
                pixels: pixels.clone(),
            });
            let bytes = |cache: &VecDeque<ScalableRender>| -> usize {
                cache.iter().map(|cached| cached.pixels.len()).sum()
            };
            while image.renders.len() > 2 || bytes(&image.renders) > render::DECODED_BUDGET {
                image.renders.pop_front();
            }
            send_scalable_frame(image, seq, size, pixels, events, gen);
        }
    }
}

/// Send a scalable render as one texture, or as 512² tiles when it exceeds the
/// adapter limit (spec §3.4).
fn send_scalable_frame(
    image: &Active,
    seq: u64,
    size: Size,
    pixels: Arc<Vec<u8>>,
    events: &EventSink,
    gen: &AtomicU64,
) {
    if u64::from(size.w) <= image.max_texture && u64::from(size.h) <= image.max_texture {
        events.send(InternalEvent::DisplayReady {
            gen: image.gen,
            seq,
            pixels,
            size,
        });
        return;
    }
    let cols = size.w.div_ceil(render::TILE);
    let rows = size.h.div_ceil(render::TILE);
    let stride = size.w as usize * 4;
    for y in 0..rows {
        for x in 0..cols {
            if gen.load(Ordering::SeqCst) != image.gen {
                return;
            }
            let key = TileKey { x, y };
            let rect = render::tile_full_rect(size, key);
            let mut tile = Vec::with_capacity(rect.area() as usize * 4);
            for row in rect.y..rect.bottom() {
                let start = row as usize * stride + rect.x as usize * 4;
                let end = start + rect.w as usize * 4;
                tile.extend_from_slice(&pixels[start..end]);
            }
            events.send(InternalEvent::TileReady {
                gen: image.gen,
                seq,
                key,
                pixels: Arc::new(tile),
            });
        }
    }
}

fn render_frame(
    image: &mut Active,
    index: u32,
    edits: &EditState,
    events: &EventSink,
    gen: &AtomicU64,
    pool: &Option<rayon::ThreadPool>,
) {
    if gen.load(Ordering::SeqCst) != image.gen {
        return;
    }
    let request = RenderRequest {
        max_dimension: None,
        quality: DecodeQuality::Full,
    };
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| image.source.frame(index, &request)));
    let frame = match result {
        Ok(Ok(frame)) => frame,
        Ok(Err(error)) => {
            events.send(InternalEvent::Failed {
                gen: image.gen,
                error,
            });
            return;
        }
        Err(_) => {
            events.send(InternalEvent::Failed {
                gen: image.gen,
                error: ViewerError::internal("decoder panicked"),
            });
            return;
        }
    };
    if frame.size() != image.meta.size {
        events.send(InternalEvent::Failed {
            gen: image.gen,
            error: ViewerError::corrupt("animation frame size changed"),
        });
        return;
    }
    image.current_frame = index;
    image.views.clear();
    let display = display_size(image.meta.size, image.meta.orientation, &edits.edits);
    let transform = display_transform(image.meta.size, image.meta.orientation, &edits.edits);
    let capped = cap_size(display, 4096);
    let target = Size::new(
        image.last_target.w.min(capped.w).max(1),
        image.last_target.h.min(capped.h).max(1),
    );
    let canvas = Canvas::new(frame.size(), Arc::new(frame.rgba8));
    let pixels = match pool {
        Some(pool) => pool
            .install(|| render::fit_pixels(&canvas, image.meta.size, display, transform, target)),
        None => render::fit_pixels(&canvas, image.meta.size, display, transform, target),
    };
    match pixels {
        Ok(pixels) if gen.load(Ordering::SeqCst) == image.gen => {
            events.send(InternalEvent::FrameReady {
                gen: image.gen,
                index,
                pixels: Arc::new(pixels),
            });
        }
        Ok(_) => {}
        Err(error) => {
            events.send(InternalEvent::Failed {
                gen: image.gen,
                error,
            });
        }
    }
}

// ------------------------------------------------------------------ prefetch

fn prefetch_lane(
    jobs: Receiver<PrefetchJob>,
    events: EventSink,
    gen: Arc<AtomicU64>,
    prepared: Arc<Mutex<VecDeque<Prepared>>>,
    budget: Arc<AtomicUsize>,
) {
    while let Ok(job) = jobs.recv() {
        if gen.load(Ordering::SeqCst) != job.gen {
            continue;
        }
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let (mut source, _) = decode::open_source(&job.path)?;
            let meta = source.meta().clone();
            let display = display_size(meta.size, meta.orientation, &[]);
            if display.is_empty() {
                return Ok::<_, ViewerError>(None);
            }
            let zoom = (job.viewport.w as f32 / display.w as f32)
                .min(job.viewport.h as f32 / display.h as f32)
                .clamp(0.05, 16.0);
            let target = Size::new(
                ((display.w as f32 * zoom).round() as u32).max(1),
                ((display.h as f32 * zoom).round() as u32).max(1),
            );
            if target.area() as usize * 4 > render::UPLOAD_BUDGET {
                return Ok(None);
            }
            let long = target.w.max(target.h).min(display.w.max(display.h)).max(1);
            let cancel = Cancel {
                generation: &gen,
                expected: job.gen,
            };
            let frame = source.frame_scaled(0, long, &cancel)?;
            let canvas = Canvas::new(frame.size(), Arc::new(frame.rgba8));
            let transform = display_transform(meta.size, meta.orientation, &[]);
            let pixels = render::fit_pixels(&canvas, meta.size, display, transform, target)?;
            Ok(Some(ViewRender {
                target,
                pixels: Arc::new(pixels),
            }))
        }));
        if gen.load(Ordering::SeqCst) != job.gen {
            continue;
        }
        let Ok(Ok(Some(view))) = result else {
            continue;
        };
        events.send(InternalEvent::PreloadReady {
            gen: job.gen,
            path: job.path.clone(),
            pixels: view.pixels.clone(),
            size: view.target,
        });
        let file = std::fs::metadata(&job.path).ok();
        if let Some((mtime, size)) = file.and_then(|f| f.modified().ok().map(|t| (t, f.len()))) {
            let bytes = view.pixels.len();
            let used = budget.load(Ordering::SeqCst);
            if used.saturating_add(bytes) <= render::DECODED_BUDGET {
                if let Ok(mut cache) = prepared.lock() {
                    cache.push_back(Prepared {
                        path: job.path,
                        mtime,
                        size,
                        view,
                    });
                    while cache.len() > 2 {
                        cache.pop_front();
                    }
                }
                budget.fetch_add(bytes, Ordering::SeqCst);
            }
        }
    }
}

// ------------------------------------------------------------------ thumbnails

fn thumb_lane(jobs: Receiver<ThumbJob>, events: EventSink, paths: Paths, gen: Arc<AtomicU64>) {
    while let Ok(job) = jobs.recv() {
        if gen.load(Ordering::SeqCst) != job.gen {
            continue;
        }
        let key = job.key;
        if let Some((pixels, size)) = read_cache(&paths, &key) {
            events.send(InternalEvent::ThumbReady {
                gen: job.gen,
                key,
                pixels: Arc::new(pixels),
                size,
            });
            continue;
        }
        let format = decode::probe_format(&key.path)
            .ok()
            .or_else(|| Format::from_path(&key.path));
        let Some(format) = format else {
            events.send(InternalEvent::ThumbFailed {
                gen: job.gen,
                key,
                error: ViewerError::corrupt("unknown format"),
            });
            continue;
        };
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            decode::decode_thumbnail(&key.path, format, key.px)
        }));
        let (data, size, orientation) = match result {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => {
                events.send(InternalEvent::ThumbFailed {
                    gen: job.gen,
                    key,
                    error,
                });
                continue;
            }
            Err(_) => {
                events.send(InternalEvent::ThumbFailed {
                    gen: job.gen,
                    key,
                    error: ViewerError::internal("thumbnail decoder panicked"),
                });
                continue;
            }
        };
        if gen.load(Ordering::SeqCst) != job.gen {
            continue;
        }
        let Ok((rgba, thumb_size)) = render::thumbnail_rgba(&data, size, key.px) else {
            events.send(InternalEvent::ThumbFailed {
                gen: job.gen,
                key,
                error: ViewerError::internal("thumbnail resize failed"),
            });
            continue;
        };
        let (rgba, thumb_size) = if orientation == Orientation::Normal {
            (rgba, thumb_size)
        } else {
            render::output_pixels(&rgba, thumb_size, orientation, &[])
        };
        if gen.load(Ordering::SeqCst) != job.gen {
            continue;
        }
        match write_cache(&paths, &key, &rgba, thumb_size) {
            Ok(()) => {}
            Err(error) => {
                tracing::warn!("thumbnail cache write failed: {}", error.log_line());
                events.send(InternalEvent::Warning {
                    gen: job.gen,
                    code: "thumb_cache_write",
                });
            }
        }
        events.send(InternalEvent::ThumbReady {
            gen: job.gen,
            key,
            pixels: Arc::new(rgba),
            size: thumb_size,
        });
    }
}

fn read_cache(paths: &Paths, key: &ThumbKey) -> Option<(Vec<u8>, Size)> {
    let path = settings::thumbnail_path(paths, key);
    let bytes = std::fs::read(path).ok()?;
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::WebP).ok()?;
    if image.width() == 0 || image.height() == 0 {
        return None;
    }
    Some((
        image.to_rgba8().into_raw(),
        Size::new(image.width(), image.height()),
    ))
}

fn write_cache(paths: &Paths, key: &ThumbKey, rgba: &[u8], size: Size) -> Result<(), ViewerError> {
    let path = settings::thumbnail_path(paths, key);
    let mut bytes = Vec::new();
    let encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut bytes);
    encoder
        .encode(rgba, size.w, size.h, image::ExtendedColorType::Rgba8)
        .map_err(|e| ViewerError::internal(format!("thumbnail encode: {e}")))?;
    settings::write_atomic_unique(&path, &bytes).map_err(|e| ViewerError::Io {
        path: path.clone(),
        kind: e.kind(),
    })
}

fn gc_cache(paths: &Paths) {
    let dir = paths.thumbnail_dir();
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    collect_files(&dir, &mut files);
    let total: u64 = files.iter().map(|(_, size, _)| *size).sum();
    if total <= CACHE_LIMIT {
        return;
    }
    let target = CACHE_LIMIT / 5 * 4;
    files.sort_by_key(|(_, _, mtime)| *mtime);
    let mut remaining = total;
    for (path, size, _) in files {
        if remaining <= target {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            remaining = remaining.saturating_sub(size);
        }
    }
    tracing::info!(freed = total - remaining, "thumbnail cache GC complete");
}

fn collect_files(dir: &Path, out: &mut Vec<(PathBuf, u64, SystemTime)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            collect_files(&path, out);
        } else if meta.is_file() {
            out.push((
                path,
                meta.len(),
                meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            ));
        }
    }
}

// ------------------------------------------------------------------ scanning

fn scan_dir(
    path: PathBuf,
    scan: u64,
    show_hidden: bool,
    scan_seq: Arc<AtomicU64>,
    events: EventSink,
) {
    let entries = match std::fs::read_dir(&path) {
        Ok(entries) => entries,
        Err(error) => {
            events.send(InternalEvent::DirFailed {
                scan,
                path,
                kind: error.kind(),
            });
            return;
        }
    };
    let mut list: Vec<DirEntry> = Vec::new();
    for entry in entries.flatten() {
        if scan_seq.load(Ordering::SeqCst) != scan {
            return;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        perf::note_stat();
        let Ok(meta) = std::fs::metadata(entry.path()) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Some(ext_format) = Format::from_path(&entry.path()) else {
            continue;
        };
        // v1.2: a scan only stats entries; magic is verified when the file is
        // opened, so a directory of N files costs N stats, not N opens.
        let path = std::path::absolute(entry.path()).unwrap_or_else(|_| entry.path());
        list.push(DirEntry {
            path,
            name,
            format: Some(ext_format),
        });
    }
    list.sort_by(|a, b| crate::core::natural_cmp(&a.path, &b.path));
    let mut first = true;
    for chunk in list.chunks(256) {
        if scan_seq.load(Ordering::SeqCst) != scan {
            return;
        }
        events.send(InternalEvent::DirScanned {
            scan,
            first,
            entries: chunk.to_vec(),
        });
        first = false;
    }
    if first {
        events.send(InternalEvent::DirScanned {
            scan,
            first: true,
            entries: Vec::new(),
        });
    }
    events.send(InternalEvent::DirScanFinished { scan });
}

// ------------------------------------------------------------------ save

fn save_image(
    snapshot: &SaveSnapshot,
    state: &EditState,
    req: &SaveRequest,
) -> Result<(), ViewerError> {
    // v1.2 keeps no full-resolution pixels between views, so Save As decodes
    // the source again in its own worker (spec v1.2 §3.4).
    let bytes = snapshot.size.area() * 4;
    if bytes > render::DECODED_BUDGET as u64 {
        return Err(ViewerError::ResourceLimit {
            limit: "512 MB decoded pixels",
            actual: bytes,
        });
    }
    let (mut source, _) = decode::open_source(&snapshot.path)?;
    let frame = source.frame(
        0,
        &RenderRequest {
            max_dimension: None,
            quality: DecodeQuality::Full,
        },
    )?;
    if frame.size() != snapshot.size {
        return Err(ViewerError::corrupt(format!(
            "source size changed from {}x{} to {}x{} while saving",
            snapshot.size.w, snapshot.size.h, frame.width, frame.height
        )));
    }
    let (pixels, size) = render::output_pixels(
        &frame.rgba8,
        frame.size(),
        snapshot.orientation,
        &state.edits,
    );
    let (bytes, encode) = match req.encode {
        crate::core::EncodeOptions::Jpeg => encode_jpeg(&pixels, size)?,
        crate::core::EncodeOptions::Png => encode_png(&pixels, size)?,
    };
    let bytes = add_metadata(bytes, encode, snapshot, &size)?;
    let mode = output_mode(&req.target, &snapshot.path);
    write_output(&req.target, &bytes, mode)
}

fn encode_jpeg(
    pixels: &[u8],
    size: Size,
) -> Result<(Vec<u8>, crate::core::EncodeOptions), ViewerError> {
    let (pixels, _) = pixels.as_chunks::<4>();
    let opaque = pixels.iter().all(|px| px[3] == 255);
    let rgb = if opaque {
        let mut rgb = Vec::with_capacity(size.area() as usize * 3);
        for px in pixels {
            rgb.extend_from_slice(&px[..3]);
        }
        rgb
    } else {
        let mut rgb = Vec::with_capacity(size.area() as usize * 3);
        for px in pixels {
            let a = u32::from(px[3]);
            for &channel in &px[..3] {
                let v = (u32::from(channel) * a + 255 * (255 - a)) / 255;
                rgb.push(v as u8);
            }
        }
        rgb
    };
    let mut out = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90);
    encoder
        .encode(&rgb, size.w, size.h, image::ExtendedColorType::Rgb8)
        .map_err(|e| ViewerError::internal(format!("jpeg encode: {e}")))?;
    Ok((out, crate::core::EncodeOptions::Jpeg))
}

fn encode_png(
    pixels: &[u8],
    size: Size,
) -> Result<(Vec<u8>, crate::core::EncodeOptions), ViewerError> {
    let (pixels, _) = pixels.as_chunks::<4>();
    let opaque = pixels.iter().all(|px| px[3] == 255);
    let mut out = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        &mut out,
        image::codecs::png::CompressionType::Default,
        image::codecs::png::FilterType::Adaptive,
    );
    if opaque {
        let mut rgb = Vec::with_capacity(size.area() as usize * 3);
        for px in pixels {
            rgb.extend_from_slice(&px[..3]);
        }
        use image::ImageEncoder;
        encoder
            .write_image(&rgb, size.w, size.h, image::ExtendedColorType::Rgb8)
            .map_err(|e| ViewerError::internal(format!("png encode: {e}")))?;
    } else {
        use image::ImageEncoder;
        let mut rgba = Vec::with_capacity(size.area() as usize * 4);
        for px in pixels {
            rgba.extend_from_slice(px);
        }
        encoder
            .write_image(&rgba, size.w, size.h, image::ExtendedColorType::Rgba8)
            .map_err(|e| ViewerError::internal(format!("png encode: {e}")))?;
    }
    Ok((out, crate::core::EncodeOptions::Png))
}

fn add_metadata(
    bytes: Vec<u8>,
    encode: crate::core::EncodeOptions,
    snapshot: &SaveSnapshot,
    size: &Size,
) -> Result<Vec<u8>, ViewerError> {
    let exif = snapshot
        .exif
        .as_deref()
        .map(|raw| decode::normalize_exif(raw, size.w, size.h));
    match encode {
        crate::core::EncodeOptions::Jpeg => {
            let mut jpeg = img_parts::jpeg::Jpeg::from_bytes(img_parts::Bytes::from(bytes))
                .map_err(|e| ViewerError::internal(format!("jpeg metadata: {e}")))?;
            use img_parts::{ImageEXIF, ImageICC};
            if let Some(exif) = exif {
                if exif.len() > 65_527 {
                    tracing::warn!("EXIF block too large for JPEG; dropped");
                } else {
                    jpeg.set_exif(Some(img_parts::Bytes::from(exif)));
                }
            }
            if let Some(icc) = snapshot.icc.as_deref() {
                if icc.len() > 16_707_345 {
                    tracing::warn!("ICC profile too large for JPEG; dropped");
                } else {
                    jpeg.set_icc_profile(Some(img_parts::Bytes::copy_from_slice(icc)));
                }
            }
            Ok(jpeg.encoder().bytes().to_vec())
        }
        crate::core::EncodeOptions::Png => {
            // The `image` PNG encoder already carried ICC/EXIF? It does not for
            // the direct encoder, so rewrite the eXIf/iCCP chunks explicitly.
            let mut png = img_parts::png::Png::from_bytes(img_parts::Bytes::from(bytes))
                .map_err(|e| ViewerError::internal(format!("png metadata: {e}")))?;
            use img_parts::{ImageEXIF, ImageICC};
            if let Some(exif) = exif {
                png.set_exif(Some(img_parts::Bytes::from(exif)));
            }
            if let Some(icc) = snapshot.icc.clone() {
                png.set_icc_profile(Some(img_parts::Bytes::copy_from_slice(&icc)));
            }
            Ok(png.encoder().bytes().to_vec())
        }
    }
}

/// Mode to preserve when overwriting an existing file. Unix keeps the source
/// file's mode; the Windows test build has no mode to preserve (ADR-0005).
#[cfg(unix)]
fn output_mode(target: &Path, source: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    let meta = std::fs::metadata(target)
        .or_else(|_| std::fs::metadata(source))
        .ok()?;
    Some(meta.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
fn output_mode(_target: &Path, _source: &Path) -> Option<u32> {
    None
}

fn write_output(target: &Path, bytes: &[u8], mode: Option<u32>) -> Result<(), ViewerError> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| ViewerError::Io {
        path: target.to_path_buf(),
        kind: e.kind(),
    })?;
    let tmp = parent.join(format!(
        ".{}.{}.tmp",
        target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "out".to_owned()),
        std::process::id()
    ));
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        set_output_mode(&file, mode)?;
        drop(file);
        std::fs::rename(&tmp, target)
    })();
    match result {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(&tmp);
            Err(ViewerError::Io {
                path: target.to_path_buf(),
                kind: error_kind(&error),
            })
        }
    }
}

#[cfg(unix)]
fn set_output_mode(file: &std::fs::File, mode: Option<u32>) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(mode) = mode {
        file.set_permissions(std::fs::Permissions::from_mode(mode))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn set_output_mode(_file: &std::fs::File, _mode: Option<u32>) -> std::io::Result<()> {
    Ok(())
}

fn error_kind(error: &std::io::Error) -> std::io::ErrorKind {
    // Map EROFS/ENOSPC to the stable kinds so the banner can name them.
    match error.raw_os_error() {
        Some(30) => std::io::ErrorKind::ReadOnlyFilesystem,
        Some(28) => std::io::ErrorKind::StorageFull,
        _ => error.kind(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Orientation, Rect};

    #[test]
    fn tile_keys_cover_and_ring() {
        let display = Size::new(3000, 1000);
        let keys = render::visible_tile_keys(display, Rect::new(600, 600, 400, 400));
        assert!(keys.contains(&TileKey { x: 1, y: 1 }));
        assert!(keys.contains(&TileKey { x: 0, y: 0 }));
        assert!(keys.contains(&TileKey { x: 2, y: 1 }));
        assert!(keys.iter().all(|k| k.x < 6 && k.y < 2));
    }

    #[test]
    fn tile_keys_at_edges_do_not_panic() {
        let display = Size::new(100, 100);
        let keys = render::visible_tile_keys(display, Rect::new(99, 99, 1, 1));
        assert_eq!(keys, vec![TileKey { x: 0, y: 0 }]);
    }

    #[test]
    fn workers_wake_the_ui() {
        use std::sync::atomic::AtomicUsize;
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::test(dir.path());
        let engine = Engine::new(paths);
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        engine.set_wake(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let src = dir.path().join("wake.png");
        image::save_buffer_with_format(
            &src,
            &[255u8, 0, 0, 255],
            1,
            1,
            image::ExtendedColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .unwrap();
        engine.open(src);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while hits.load(Ordering::SeqCst) == 0 {
            assert!(std::time::Instant::now() < deadline, "no wake-up");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn display_edit_state_defaults() {
        let state = EditState::default();
        assert_eq!(state.orientation, Orientation::Normal);
        assert!(state.edits.is_empty());
    }
}
