//! Cross-module contract checks from spec §8.3.

use crate::core::*;

#[test]
fn command_all_is_nineteen() {
    assert_eq!(Command::ALL.len(), 19);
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

fn source_meta() -> SourceMeta {
    SourceMeta {
        format: Format::Pdf,
        frame_count: 3,
        page: 1,
        delays: Vec::new(),
        orientation: Orientation::Normal,
        icc_profile: None,
        capabilities: Capabilities {
            scalable_render: true,
            multi_page: true,
            ..Capabilities::default()
        },
        size: Size::new(794, 1123),
    }
}

struct FakeSource(SourceMeta);

impl ImageSource for FakeSource {
    fn meta(&self) -> &SourceMeta {
        &self.0
    }

    fn frame(&mut self, _index: u32, _req: &RenderRequest) -> Result<Frame, ViewerError> {
        Err(ViewerError::internal("not used"))
    }
}

#[test]
fn page_meta_defaults_to_the_current_meta() {
    let mut source = FakeSource(source_meta());
    let meta = source.page_meta(2).unwrap();
    assert_eq!(meta.page, 1);
    assert_eq!(meta.size, Size::new(794, 1123));
    assert!(meta.capabilities.multi_page);
}

#[test]
fn render_target_is_part_of_the_view_request() {
    let request = ViewRequest::Render {
        target: Size::new(1920, 1080),
    };
    assert!(matches!(
        request,
        ViewRequest::Render {
            target: Size { w: 1920, h: 1080 }
        }
    ));
}

#[test]
fn raw_extension_list_matches_rawler() {
    let raw = Format::Raw.extensions();
    assert_eq!(raw.len(), 29);
    for ext in ["orf", "srw", "cr3", "dng", "raf"] {
        assert!(raw.contains(&ext), "{ext}");
    }
}
