//! Process-wide cancellation epoch for external tools (v1.1 §3.3).
//!
//! Changing the image or the page must SIGKILL an in-flight `pdfinfo` /
//! `pdftoppm` child instead of waiting for its timeout. The Engine bumps this
//! epoch whenever it bumps the generation; `subprocess::run` captures it at
//! spawn and kills the child when it moves on.

use std::sync::atomic::{AtomicU64, Ordering};

static EPOCH: AtomicU64 = AtomicU64::new(0);

pub fn bump() -> u64 {
    EPOCH.fetch_add(1, Ordering::SeqCst) + 1
}

pub fn generation() -> u64 {
    EPOCH.load(Ordering::SeqCst)
}
