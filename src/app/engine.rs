//! Background lanes, generation filtering and the public Engine API (spec §3.3–§3.5).

use std::io::Write;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use crossbeam_channel::{bounded, Receiver, Sender, TrySendError};

use crate::core::{
    display_size, display_transform, DirEntry, Edit, Event, Format, Generation, ImageSource,
    Orientation, SaveRequest, Size, SourceMeta, ThumbKey, TileKey, ViewRequest, ViewerError,
};
use crate::decode;
use crate::render::{self, Level, Pyramid};
use crate::settings::{self, Paths};

const JOB_CHANNEL: usize = 2;
const EVENT_CHANNEL: usize = 32;
const THUMB_CHANNEL: usize = 64;
const DRAIN_EVENTS: usize = 64;
const DRAIN_BYTES: usize = 16 * 1024 * 1024;
const CACHE_LIMIT: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub struct EditState {
    pub source_size: Size,
    pub orientation: Orientation,
    pub edits: Vec<Edit>,
}

#[derive(Clone, Debug)]
struct SaveSnapshot {
    gen: Generation,
    path: PathBuf,
    pixels: Arc<Vec<u8>>,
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
        pixels: Arc<Vec<u8>>,
        exif: Option<Arc<[u8]>>,
        icc: Option<Arc<[u8]>>,
    },
    OpenedFailed {
        gen: Generation,
        error: ViewerError,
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
    view_seq: Mutex<u64>,
    scan_seq: Arc<AtomicU64>,
    show_hidden: Arc<AtomicBool>,
    pending_open: Arc<Mutex<Option<(Generation, PathBuf)>>>,
    edits: Arc<Mutex<EditState>>,
    save_snapshot: Arc<Mutex<Option<SaveSnapshot>>>,
}

impl Engine {
    pub fn new(paths: Paths) -> Engine {
        let (jobs_tx, jobs_rx) = bounded::<Job>(JOB_CHANNEL);
        let (events_tx, events_rx) = bounded::<InternalEvent>(EVENT_CHANNEL);
        let events_tx = EventSink::new(events_tx);
        let (thumbs_tx, thumbs_rx) = bounded::<ThumbJob>(THUMB_CHANNEL);
        let (prefetch_tx, prefetch_rx) = bounded::<PrefetchJob>(2);
        let gen = Arc::new(AtomicU64::new(0));
        let view_seq = Mutex::new(0);
        let scan_seq = Arc::new(AtomicU64::new(1));
        let show_hidden = Arc::new(AtomicBool::new(false));
        let pending_open = Arc::new(Mutex::new(None));
        let edits = Arc::new(Mutex::new(EditState::default()));
        let save_snapshot = Arc::new(Mutex::new(None));

        {
            let events = events_tx.clone();
            let gen = gen.clone();
            let pending_open = pending_open.clone();
            let jobs_rx = jobs_rx;
            std::thread::Builder::new()
                .name("decode-lane".to_owned())
                .spawn(move || {
                    decode_lane(jobs_rx, events, gen, pending_open);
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
            std::thread::Builder::new()
                .name("prefetch-lane".to_owned())
                .spawn(move || prefetch_lane(prefetch_rx, events, gen))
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
            view_seq,
            scan_seq,
            show_hidden,
            pending_open,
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
        *self.view_seq.lock().unwrap() = 0;
        *self.edits.lock().unwrap() = EditState::default();
        *self.save_snapshot.lock().unwrap() = None;
        *self.pending_open.lock().unwrap() = Some((gen, path.clone()));
        let _ = self.jobs.try_send(Job {
            gen,
            kind: JobKind::Open { path },
        });
        gen
    }

    pub fn set_show_hidden(&self, show: bool) {
        self.show_hidden.store(show, Ordering::SeqCst);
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
        std::thread::Builder::new()
            .name("save-worker".to_owned())
            .spawn(move || {
                if gen_now.load(Ordering::SeqCst) != gen {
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
                    pixels,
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
                        pixels: pixels.clone(),
                        size: meta.size,
                        orientation: meta.orientation,
                        exif,
                        icc,
                    });
                    bytes += pixels.len();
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
    source: Box<dyn ImageSource>,
    meta: SourceMeta,
    pyramid: Pyramid,
    current_frame: u32,
    last_target: Size,
    last_view: Option<ViewRequest>,
}

fn decode_lane(
    jobs: Receiver<Job>,
    events: EventSink,
    gen: Arc<AtomicU64>,
    pending_open: Arc<Mutex<Option<(Generation, PathBuf)>>>,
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
        if let Some((g, path)) = take_pending(&pending_open, gen.load(Ordering::SeqCst)) {
            active = open_image(g, path, &events, &gen);
        }
        let Ok(job) = jobs.recv() else {
            return;
        };
        if let Some((g, path)) = take_pending(&pending_open, gen.load(Ordering::SeqCst)) {
            active = open_image(g, path, &events, &gen);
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
                    active = open_image(job.gen, path, &events, &gen);
                }
            }
            JobKind::Display { seq, view, edits } => {
                let Some(image) = active.as_mut() else {
                    continue;
                };
                render_view(image, seq, view, &edits, &events, &gen, &rayon_pool);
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
) -> Option<Active> {
    if gen.load(Ordering::SeqCst) != gen_at_open {
        return None;
    }
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let (mut source, metadata) = decode::open_source(&path)?;
        let frame = source.frame(
            0,
            &crate::core::RenderRequest {
                max_dimension: None,
                quality: crate::core::DecodeQuality::Full,
            },
        )?;
        Ok::<_, ViewerError>((source, metadata, frame))
    }));
    let (source, _metadata, frame) = match result {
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
    let size = frame.size();
    let mut meta = source.meta().clone();
    meta.size = size;
    meta.orientation = frame.orientation;
    let pixels = Arc::new(frame.rgba8);
    let level0 = Arc::new(Level::new(0, size, pixels.clone()));
    let pyramid = Pyramid::new(level0, render::DECODED_BUDGET);
    let exif = source.raw_exif();
    let icc = frame.icc_profile.clone().or_else(|| {
        meta.icc_profile
            .clone()
            .map(|v| Arc::from(v.into_boxed_slice()))
    });
    tracing::info!(
        path = %path.display(),
        format = meta.format.display_name(),
        width = size.w,
        height = size.h,
        frames = meta.frame_count,
        "opened"
    );
    events.send(InternalEvent::Opened {
        gen: gen_at_open,
        path: path.clone(),
        meta: meta.clone(),
        pixels: pixels.clone(),
        exif,
        icc,
    });
    let target = cap_size(size, 4096);
    Some(Active {
        gen: gen_at_open,
        source,
        meta,
        pyramid,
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

fn render_view(
    image: &mut Active,
    seq: u64,
    view: ViewRequest,
    edits: &EditState,
    events: &EventSink,
    gen: &AtomicU64,
    pool: &Option<rayon::ThreadPool>,
) {
    if edits.source_size != image.meta.size || edits.source_size.is_empty() {
        return;
    }
    let display = display_size(image.meta.size, image.meta.orientation, &edits.edits);
    let transform = display_transform(image.meta.size, image.meta.orientation, &edits.edits);
    match view {
        ViewRequest::Fit { level, target } => {
            image.last_target = target;
            image.last_view = Some(view);
            let level_arc = match image.pyramid.get_or_build(level) {
                Ok(level) => level,
                Err(error) => {
                    events.send(InternalEvent::Failed {
                        gen: image.gen,
                        error,
                    });
                    return;
                }
            };
            if gen.load(Ordering::SeqCst) != image.gen {
                return;
            }
            let result = match pool {
                Some(pool) => {
                    pool.install(|| render::fit_pixels(&level_arc, display, transform, target))
                }
                None => render::fit_pixels(&level_arc, display, transform, target),
            };
            match result {
                Ok(pixels) if gen.load(Ordering::SeqCst) == image.gen => {
                    events.send(InternalEvent::DisplayReady {
                        gen: image.gen,
                        seq,
                        pixels: Arc::new(pixels),
                        size: target,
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
        ViewRequest::Tiles { level, rect, scale } => {
            image.last_view = Some(view);
            let level_arc = match image.pyramid.get_or_build(level) {
                Ok(level) => level,
                Err(error) => {
                    events.send(InternalEvent::Failed {
                        gen: image.gen,
                        error,
                    });
                    return;
                }
            };
            let keys = render::visible_tile_keys(display, level, rect);
            let nearest = scale >= 1.0;
            for key in keys {
                if gen.load(Ordering::SeqCst) != image.gen {
                    return;
                }
                let (pixels, _size) =
                    render::tile_pixels(&level_arc, display, transform, key, nearest);
                events.send(InternalEvent::TileReady {
                    gen: image.gen,
                    seq,
                    key,
                    pixels: Arc::new(pixels),
                });
            }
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
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        image.source.frame(
            index,
            &crate::core::RenderRequest {
                max_dimension: None,
                quality: crate::core::DecodeQuality::Full,
            },
        )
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
    if frame.size() != image.meta.size {
        events.send(InternalEvent::Failed {
            gen: image.gen,
            error: ViewerError::corrupt("animation frame size changed"),
        });
        return;
    }
    image.current_frame = index;
    // Replace level 0 so the tile path follows the animation (spec §5.5).
    let level0 = Arc::new(Level::new(0, frame.size(), Arc::new(frame.rgba8)));
    image.pyramid = Pyramid::new(level0, render::DECODED_BUDGET);
    let display = display_size(image.meta.size, image.meta.orientation, &edits.edits);
    let transform = display_transform(image.meta.size, image.meta.orientation, &edits.edits);
    let capped = cap_size(display, 4096);
    let target = Size::new(
        image.last_target.w.min(capped.w).max(1),
        image.last_target.h.min(capped.h).max(1),
    );
    let level_arc = match image.pyramid.get_or_build(0) {
        Ok(level) => level,
        Err(error) => {
            events.send(InternalEvent::Failed {
                gen: image.gen,
                error,
            });
            return;
        }
    };
    let pixels = match pool {
        Some(pool) => pool.install(|| render::fit_pixels(&level_arc, display, transform, target)),
        None => render::fit_pixels(&level_arc, display, transform, target),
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

fn prefetch_lane(jobs: Receiver<PrefetchJob>, events: EventSink, gen: Arc<AtomicU64>) {
    while let Ok(job) = jobs.recv() {
        if gen.load(Ordering::SeqCst) != job.gen {
            continue;
        }
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let (mut source, _) = decode::open_source(&job.path)?;
            let frame = source.frame(
                0,
                &crate::core::RenderRequest {
                    max_dimension: None,
                    quality: crate::core::DecodeQuality::Full,
                },
            )?;
            let display = display_size(frame.size(), frame.orientation, &[]);
            let zoom = if display.is_empty() {
                1.0
            } else {
                (job.viewport.w as f32 / display.w as f32)
                    .min(job.viewport.h as f32 / display.h as f32)
                    .clamp(0.05, 16.0)
            };
            let target = Size::new(
                ((display.w as f32 * zoom).round() as u32).max(1),
                ((display.h as f32 * zoom).round() as u32).max(1),
            );
            if target.area() as usize * 4 > render::UPLOAD_BUDGET {
                return Ok(None);
            }
            let level = render::select_level(display, target, render::max_level(display));
            let frame_size = frame.size();
            let orientation = frame.orientation;
            let level0 = Arc::new(Level::new(0, frame_size, Arc::new(frame.rgba8)));
            let mut pyramid = Pyramid::new(level0, render::DECODED_BUDGET);
            let level = pyramid.get_or_build(level)?;
            let transform = display_transform(frame_size, orientation, &[]);
            let pixels = render::fit_pixels(&level, display, transform, target)?;
            Ok::<_, ViewerError>(Some((pixels, target)))
        }));
        if gen.load(Ordering::SeqCst) != job.gen {
            continue;
        }
        if let Ok(Ok(Some((pixels, size)))) = result {
            events.send(InternalEvent::PreloadReady {
                gen: job.gen,
                path: job.path,
                pixels: Arc::new(pixels),
                size,
            });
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
    settings::write_atomic(&path, &bytes).map_err(|e| ViewerError::Io {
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
        let Ok(meta) = std::fs::metadata(entry.path()) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Some(ext_format) = Format::from_path(&entry.path()) else {
            continue;
        };
        let path = std::path::absolute(entry.path()).unwrap_or_else(|_| entry.path());
        let magic = decode::read_head(&path)
            .ok()
            .and_then(|head| decode::magic_format(&head));
        let format = if decode::magic_matches(ext_format, magic) {
            Some(ext_format)
        } else {
            None
        };
        list.push(DirEntry { path, name, format });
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
    let (pixels, size) = render::output_pixels(
        &snapshot.pixels,
        snapshot.size,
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
        let keys = render::visible_tile_keys(display, 0, Rect::new(600, 600, 400, 400));
        assert!(keys.contains(&TileKey {
            level: 0,
            x: 1,
            y: 1
        }));
        assert!(keys.contains(&TileKey {
            level: 0,
            x: 0,
            y: 0
        }));
        assert!(keys.contains(&TileKey {
            level: 0,
            x: 2,
            y: 1
        }));
        assert!(keys.iter().all(|k| k.x < 6 && k.y < 2));
    }

    #[test]
    fn tile_keys_at_edges_do_not_panic() {
        let display = Size::new(100, 100);
        let keys = render::visible_tile_keys(display, 3, Rect::new(99, 99, 1, 1));
        assert_eq!(
            keys,
            vec![TileKey {
                level: 3,
                x: 0,
                y: 0
            }]
        );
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
