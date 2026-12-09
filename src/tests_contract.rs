//! Cross-module contract checks from spec §8.3.

use crate::core::*;

#[test]
fn command_all_is_seventeen() {
    assert_eq!(Command::ALL.len(), 17);
}

#[test]
fn rect_clamps_inside() {
    let size = Size::new(10, 10);
    assert_eq!(
        Rect::new(8, 8, 5, 5).clamped_to(size),
        Rect::new(5, 5, 5, 5)
    );
    assert_eq!(
        Rect::new(0, 0, 20, 20).clamped_to(size),
        Rect::new(0, 0, 10, 10)
    );
}
