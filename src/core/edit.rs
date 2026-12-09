//! Non-destructive Edit history and the affine maps that fold Orientation and
//! Edit history into display coordinates (spec §6.1–§6.3, §3.4).

use crate::core::types::{Orientation, Rect, Size};

/// v1 exposes Rotation (±90°) and Crop (spec §6.1).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edit {
    Rotate(i8),
    Crop(Rect),
}

impl Edit {
    pub fn apply_size(self, size: Size) -> Size {
        match self {
            Edit::Rotate(_) => Size::new(size.h, size.w),
            Edit::Crop(r) => Size::new(r.w.max(1), r.h.max(1)),
        }
    }
}

/// `[Edit] + cursor`; the redo tail is kept but not exposed in v1.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct EditHistory {
    edits: Vec<Edit>,
    cursor: usize,
}

impl EditHistory {
    pub fn new() -> EditHistory {
        EditHistory::default()
    }

    pub fn edits(&self) -> &[Edit] {
        &self.edits
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Edits currently applied, i.e. everything before the cursor.
    pub fn applied(&self) -> &[Edit] {
        &self.edits[..self.cursor]
    }

    pub fn is_empty(&self) -> bool {
        self.cursor == 0
    }

    /// Push a new Edit, truncating the redo tail (spec §6.3 invariant 5).
    pub fn push(&mut self, edit: Edit) {
        self.edits.truncate(self.cursor);
        self.edits.push(edit);
        self.cursor = self.edits.len();
    }

    /// Undo moves the cursor only; returns false when nothing is applied.
    pub fn undo(&mut self) -> bool {
        if self.cursor > 0 {
            self.cursor -= 1;
            true
        } else {
            false
        }
    }

    pub fn clear(&mut self) {
        self.edits.clear();
        self.cursor = 0;
    }

    /// `Dirty = History != Snapshot` (spec §6.1). Only the applied prefix is
    /// part of History; the hidden redo tail cannot make the image dirty.
    pub fn is_dirty(&self, snapshot: &EditHistory) -> bool {
        self.applied() != snapshot.applied()
    }
}

/// Integer affine map with coefficients in {−1, 0, 1}: rotations, flips and
/// crops compose without rounding.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Affine {
    pub a: i64,
    pub b: i64,
    pub c: i64,
    pub d: i64,
    pub tx: i64,
    pub ty: i64,
}

impl Affine {
    pub const IDENTITY: Affine = Affine {
        a: 1,
        b: 0,
        c: 0,
        d: 1,
        tx: 0,
        ty: 0,
    };

    pub fn map(self, x: i64, y: i64) -> (i64, i64) {
        (
            self.a * x + self.b * y + self.tx,
            self.c * x + self.d * y + self.ty,
        )
    }

    pub fn map_f32(self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a as f32 * x + self.b as f32 * y + self.tx as f32,
            self.c as f32 * x + self.d as f32 * y + self.ty as f32,
        )
    }

    /// Map the centre of display pixel `(x, y)` and return the containing
    /// source pixel index. The affine is expressed in continuous coordinates
    /// (pixel corners), so the half-pixel offset is added before mapping.
    pub fn map_center(self, x: u32, y: u32) -> (i64, i64) {
        let (fx, fy) = self.map_f32(x as f32 + 0.5, y as f32 + 0.5);
        (fx.floor() as i64, fy.floor() as i64)
    }

    /// `self ∘ inner`: apply `inner` first, then `self`.
    pub fn compose(self, inner: Affine) -> Affine {
        Affine {
            a: self.a * inner.a + self.b * inner.c,
            b: self.a * inner.b + self.b * inner.d,
            tx: self.a * inner.tx + self.b * inner.ty + self.tx,
            c: self.c * inner.a + self.d * inner.c,
            d: self.c * inner.b + self.d * inner.d,
            ty: self.c * inner.tx + self.d * inner.ty + self.ty,
        }
    }

    /// Inverse of a signed permutation matrix; translation is transformed too.
    pub fn inverse(self) -> Affine {
        // For a signed permutation, the inverse matrix is the transpose.
        let a = self.a;
        let b = self.c;
        let c = self.b;
        let d = self.d;
        let tx = -(a * self.tx + b * self.ty);
        let ty = -(c * self.tx + d * self.ty);
        Affine { a, b, c, d, tx, ty }
    }

    pub fn apply_size(self, size: Size) -> Size {
        let w = i64::from(size.w);
        let h = i64::from(size.h);
        let (x0, y0) = self.map(0, 0);
        let (x1, y1) = self.map(w, h);
        Size::new(
            (x1 - x0).unsigned_abs() as u32,
            (y1 - y0).unsigned_abs() as u32,
        )
    }
}

fn orientation_affine(orientation: Orientation, src: Size) -> Affine {
    let w = i64::from(src.w);
    let h = i64::from(src.h);
    match orientation {
        Orientation::Normal => Affine::IDENTITY,
        Orientation::FlipH => Affine {
            a: -1,
            tx: w,
            ..Affine::IDENTITY
        },
        Orientation::Rotate180 => Affine {
            a: -1,
            d: -1,
            tx: w,
            ty: h,
            ..Affine::IDENTITY
        },
        Orientation::FlipV => Affine {
            d: -1,
            ty: h,
            ..Affine::IDENTITY
        },
        Orientation::Transpose => Affine {
            a: 0,
            b: 1,
            c: 1,
            d: 0,
            tx: 0,
            ty: 0,
        },
        Orientation::Rotate90 => Affine {
            a: 0,
            b: 1,
            c: -1,
            d: 0,
            tx: 0,
            ty: h,
        },
        Orientation::Transverse => Affine {
            a: 0,
            b: -1,
            c: -1,
            d: 0,
            tx: w,
            ty: h,
        },
        Orientation::Rotate270 => Affine {
            a: 0,
            b: -1,
            c: 1,
            d: 0,
            tx: w,
            ty: 0,
        },
    }
}

fn edit_affine(edit: Edit, before: Size) -> Affine {
    let w = i64::from(before.w);
    let h = i64::from(before.h);
    match edit {
        Edit::Rotate(turns) => match turns.rem_euclid(4) {
            0 => Affine::IDENTITY,
            1 => Affine {
                a: 0,
                b: 1,
                c: -1,
                d: 0,
                tx: 0,
                ty: h,
            },
            2 => Affine {
                a: -1,
                b: 0,
                c: 0,
                d: -1,
                tx: w,
                ty: h,
            },
            _ => Affine {
                a: 0,
                b: -1,
                c: 1,
                d: 0,
                tx: w,
                ty: 0,
            },
        },
        Edit::Crop(rect) => Affine {
            a: 1,
            b: 0,
            c: 0,
            d: 1,
            tx: i64::from(rect.x),
            ty: i64::from(rect.y),
        },
    }
}

/// Size after Orientation and every applied Edit.
pub fn display_size(src: Size, orientation: Orientation, edits: &[Edit]) -> Size {
    let mut size = orientation.apply_to_size(src);
    for edit in edits {
        size = edit.apply_size(size);
    }
    size
}

/// Map final display pixels back to stored source pixels.
pub fn display_transform(src: Size, orientation: Orientation, edits: &[Edit]) -> Affine {
    let mut before = orientation.apply_to_size(src);
    let mut steps: Vec<Affine> = Vec::with_capacity(edits.len());
    for edit in edits {
        steps.push(edit_affine(*edit, before));
        before = edit.apply_size(before);
    }
    let mut chain = Affine::IDENTITY;
    for step in steps.into_iter().rev() {
        chain = step.compose(chain);
    }
    orientation_affine(orientation, src).compose(chain)
}

/// Map from *display* pixels to *source* pixels at any pyramid level: the level
/// is a uniform 2^k downscale, so callers scale coordinates around this map.
#[cfg(test)]
mod tests {
    use super::*;

    fn size(w: u32, h: u32) -> Size {
        Size::new(w, h)
    }

    #[test]
    fn history_push_undo_and_dirty() {
        let mut h = EditHistory::new();
        assert!(h.is_empty());
        h.push(Edit::Rotate(1));
        h.push(Edit::Crop(Rect::new(1, 2, 3, 4)));
        assert_eq!(h.cursor(), 2);
        let saved = h.clone();
        assert!(!h.is_dirty(&saved));
        assert!(h.undo());
        assert!(h.is_dirty(&saved));
        h.push(Edit::Crop(Rect::new(0, 0, 2, 2)));
        assert_eq!(h.edits().len(), 2, "redo tail truncated");
        assert_eq!(h.cursor(), 2);
    }

    #[test]
    fn orientation_maps_match_exif() {
        let src = size(3, 2);
        // Oriented sizes: Normal 3x2, Rotate90 2x3.
        for o in [
            Orientation::Normal,
            Orientation::FlipH,
            Orientation::Rotate180,
            Orientation::FlipV,
            Orientation::Transpose,
            Orientation::Rotate90,
            Orientation::Transverse,
            Orientation::Rotate270,
        ] {
            let oriented = o.apply_to_size(src);
            let t = display_transform(src, o, &[]);
            for y in 0..oriented.h as i64 {
                for x in 0..oriented.w as i64 {
                    let (sx, sy) = t.map_center(x as u32, y as u32);
                    assert!((0..3).contains(&sx), "{o:?} x={x} -> {sx}");
                    assert!((0..2).contains(&sy), "{o:?} y={y} -> {sy}");
                    assert_eq!(o.map_to_source(src, x, y), (sx, sy));
                }
            }
        }
    }

    #[test]
    fn orientation_affine_roundtrips() {
        let src = size(5, 3);
        for o in [
            Orientation::Normal,
            Orientation::FlipH,
            Orientation::Rotate180,
            Orientation::FlipV,
            Orientation::Transpose,
            Orientation::Rotate90,
            Orientation::Transverse,
            Orientation::Rotate270,
        ] {
            let oriented = o.apply_to_size(src);
            let t = display_transform(src, o, &[]);
            let inv = t.inverse();
            for y in 0..oriented.h as i64 {
                for x in 0..oriented.w as i64 {
                    let p = t.map_center(x as u32, y as u32);
                    assert_eq!(inv.map_center(p.0 as u32, p.1 as u32), (x, y), "{o:?}");
                }
            }
        }
    }

    #[test]
    fn rotation_cw_moves_top_left_to_top_right() {
        // 3x2 image [a b c / d e f]; CW is 2x3 with columns reversed.
        let src = size(3, 2);
        let edits = [Edit::Rotate(1)];
        let t = display_transform(src, Orientation::Normal, &edits);
        assert_eq!(display_size(src, Orientation::Normal, &edits), size(2, 3));
        // New (0,0) is old (0,1) = d.
        assert_eq!(t.map_center(0, 0), (0, 1));
        // New (1,0) is old (0,0) = a.
        assert_eq!(t.map_center(1, 0), (0, 0));
        // New (0,2) is old (2,1) = f.
        assert_eq!(t.map_center(0, 2), (2, 1));
    }

    #[test]
    fn crop_offsets_in_edited_space() {
        let src = size(10, 8);
        let edits = [Edit::Rotate(1), Edit::Crop(Rect::new(1, 2, 4, 3))];
        let t = display_transform(src, Orientation::Normal, &edits);
        assert_eq!(display_size(src, Orientation::Normal, &edits), size(4, 3));
        // After CW rotation the oriented size is 8x10. Crop (1,2) then maps
        // back to rotated coordinates (1,2), then to source.
        let rot = display_transform(src, Orientation::Normal, &edits[..1]);
        assert_eq!(t.map_f32(0.5, 0.5), rot.map_f32(1.5, 2.5));
    }

    #[test]
    fn orientation_size_swaps() {
        assert_eq!(Orientation::Rotate90.apply_to_size(size(3, 2)), size(2, 3));
        assert_eq!(
            Orientation::Transverse.apply_to_size(size(3, 2)),
            size(2, 3)
        );
        assert_eq!(Orientation::FlipH.apply_to_size(size(3, 2)), size(3, 2));
    }
}
