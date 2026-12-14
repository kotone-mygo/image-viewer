//! Opt-in perf log for v1.2 acceptance (S4). Set `IMAGE_VIEWER_PERF=1` to get
//! one `perf` line per display render with the timings and I/O counters the
//! acceptance plan asks for.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(false);
static OPENS: AtomicU64 = AtomicU64::new(0);
static STATS: AtomicU64 = AtomicU64::new(0);
static WRITES: AtomicU64 = AtomicU64::new(0);

pub fn init_from_env() {
    let enabled = std::env::var_os("IMAGE_VIEWER_PERF").is_some_and(|v| v != "0");
    ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn note_open() {
    OPENS.fetch_add(1, Ordering::Relaxed);
}

pub fn note_stat() {
    STATS.fetch_add(1, Ordering::Relaxed);
}

pub fn note_write() {
    WRITES.fetch_add(1, Ordering::Relaxed);
}

/// Counters since the last display render.
pub fn take_counters() -> (u64, u64, u64) {
    (
        OPENS.swap(0, Ordering::Relaxed),
        STATS.swap(0, Ordering::Relaxed),
        WRITES.swap(0, Ordering::Relaxed),
    )
}
