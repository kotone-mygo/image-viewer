//! Core value types and the v1 public contract (spec §3.2).
//!
//! This module only depends on `std`, `serde` and `thiserror`; it never touches
//! `image`, `egui`, `wgpu` or `rfd` (spec §3.1).

mod command;
mod edit;
mod order;
mod types;

pub use command::{Command, CommandContext, UiMode};
pub use edit::{display_size, display_transform, Affine, Edit, EditHistory};
pub use order::natural_cmp;
pub use types::{
    Cancel, Capabilities, DecodeQuality, DirEntry, EncodeOptions, Event, Format, Frame, Generation,
    ImageSource, Orientation, Rect, RenderRequest, SaveRequest, Size, SourceMeta, ThumbKey,
    TileKey, ViewRequest, ViewerError,
};
