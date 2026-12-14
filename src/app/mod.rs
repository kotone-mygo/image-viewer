//! Application wiring: background lanes (Engine) and the eframe viewer.

mod engine;
mod viewer;

#[cfg(debug_assertions)]
pub(crate) mod capture;

pub use engine::{EditState, Engine};
pub use viewer::{run, ViewerApp};
pub(crate) mod perf;
