//! 影像檢視器 — Linux-first image viewer.
//!
//! Module boundaries follow the v1 contract: `core` is dependency-free,
//! `decode`/`render`/`settings` build on it, `ui` may use `render`, and `app`
//! wires everything to eframe.

pub mod app;
pub mod cli;
pub mod core;
pub mod decode;
pub mod render;
pub mod settings;
pub mod ui;

pub use cli::cli_main;

#[cfg(test)]
mod tests_contract;
