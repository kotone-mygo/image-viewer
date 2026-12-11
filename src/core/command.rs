//! The 19 v1.1 commands. This table is the single source for the toolbar, the
//! `?` overlay and the acceptance audit (spec §5.6).

/// The coarse UI mode that drives the enablement matrix (spec §5.6).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum UiMode {
    #[default]
    Empty,
    View,
    /// Crop mode: only the crop bar, Esc and Enter exist.
    Crop,
    /// SaveDialog / ConfirmOverwrite / Saving.
    Busy,
    /// ConfirmUnsaved / settings / help.
    Modal,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct CommandContext {
    pub mode: UiMode,
    /// An editable Still is open (single frame, v1 format).
    pub editable_still: bool,
    pub has_history: bool,
    pub is_animation: bool,
    pub multi_page: bool,
    pub page: u32,
    pub frame_count: u32,
    pub list_len: usize,
    pub list_index: Option<usize>,
    pub image_is_1x1: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum Command {
    Open,
    Prev,
    Next,
    PagePrev,
    PageNext,
    ZoomIn,
    ZoomOut,
    Fit,
    Actual,
    RotateCw,
    RotateCcw,
    Crop,
    Undo,
    SaveAs,
    Fullscreen,
    ToggleList,
    Help,
    Settings,
    PlayPause,
}

impl Command {
    pub const ALL: [Command; 19] = [
        Command::Open,
        Command::Prev,
        Command::Next,
        Command::PagePrev,
        Command::PageNext,
        Command::ZoomIn,
        Command::ZoomOut,
        Command::Fit,
        Command::Actual,
        Command::RotateCw,
        Command::RotateCcw,
        Command::Crop,
        Command::Undo,
        Command::SaveAs,
        Command::Fullscreen,
        Command::ToggleList,
        Command::Help,
        Command::Settings,
        Command::PlayPause,
    ];

    /// The one enablement matrix (spec §5.6).
    pub fn enabled(self, ctx: CommandContext) -> bool {
        use UiMode::*;
        if matches!(ctx.mode, Crop | Busy | Modal) {
            return false;
        }
        let viewing = ctx.mode == View;
        match self {
            Command::Open | Command::Fullscreen | Command::Help | Command::Settings => {
                matches!(ctx.mode, Empty | View)
            }
            Command::Prev => viewing && ctx.list_len > 1 && ctx.list_index.is_some_and(|i| i > 0),
            Command::Next => {
                viewing && ctx.list_len > 1 && ctx.list_index.is_some_and(|i| i + 1 < ctx.list_len)
            }
            Command::PagePrev => viewing && ctx.multi_page && ctx.frame_count > 1 && ctx.page > 0,
            Command::PageNext => {
                viewing && ctx.multi_page && ctx.frame_count > 1 && ctx.page + 1 < ctx.frame_count
            }
            Command::ZoomIn | Command::ZoomOut | Command::Fit | Command::Actual => viewing,
            Command::RotateCw | Command::RotateCcw => viewing && ctx.editable_still,
            Command::Crop => viewing && ctx.editable_still && !ctx.image_is_1x1,
            Command::Undo | Command::SaveAs => viewing && ctx.editable_still && ctx.has_history,
            Command::ToggleList => viewing,
            Command::PlayPause => viewing && ctx.is_animation,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(mode: UiMode) -> CommandContext {
        CommandContext {
            mode,
            editable_still: true,
            has_history: false,
            is_animation: false,
            multi_page: false,
            page: 0,
            frame_count: 1,
            list_len: 3,
            list_index: Some(1),
            image_is_1x1: false,
        }
    }

    #[test]
    fn table_has_nineteen_unique_commands() {
        assert_eq!(Command::ALL.len(), 19);
        let mut seen = std::collections::BTreeSet::new();
        for c in Command::ALL {
            assert!(seen.insert(c));
        }
    }

    #[test]
    fn empty_only_allows_open_fullscreen_help_settings() {
        let c = ctx(UiMode::Empty);
        for cmd in Command::ALL {
            let expected = matches!(
                cmd,
                Command::Open | Command::Fullscreen | Command::Help | Command::Settings
            );
            assert_eq!(cmd.enabled(c), expected, "{cmd:?}");
        }
    }

    #[test]
    fn busy_and_modal_disable_everything() {
        for mode in [UiMode::Busy, UiMode::Modal, UiMode::Crop] {
            let c = ctx(mode);
            for cmd in Command::ALL {
                assert!(!cmd.enabled(c), "{cmd:?} in {mode:?}");
            }
        }
    }

    #[test]
    fn view_conditions_follow_spec() {
        let c = ctx(UiMode::View);
        assert!(Command::Prev.enabled(c));
        assert!(Command::Next.enabled(c));
        assert!(!Command::Undo.enabled(c));
        assert!(!Command::SaveAs.enabled(c));
        assert!(!Command::PlayPause.enabled(c));

        let mut c = ctx(UiMode::View);
        c.list_index = Some(0);
        assert!(!Command::Prev.enabled(c));
        c.list_index = Some(2);
        assert!(!Command::Next.enabled(c));

        let mut c = ctx(UiMode::View);
        c.editable_still = false;
        for cmd in [
            Command::RotateCw,
            Command::RotateCcw,
            Command::Crop,
            Command::Undo,
            Command::SaveAs,
        ] {
            assert!(!cmd.enabled(c), "{cmd:?}");
        }

        let mut c = ctx(UiMode::View);
        c.image_is_1x1 = true;
        assert!(!Command::Crop.enabled(c));
        assert!(Command::RotateCw.enabled(c));

        let mut c = ctx(UiMode::View);
        c.is_animation = true;
        assert!(Command::PlayPause.enabled(c));
        assert!(!Command::Crop.enabled(c) || c.editable_still);
    }

    #[test]
    fn page_commands_need_a_multipage_source() {
        let mut c = ctx(UiMode::View);
        c.multi_page = true;
        c.frame_count = 3;
        c.page = 1;
        assert!(Command::PagePrev.enabled(c));
        assert!(Command::PageNext.enabled(c));

        c.page = 0;
        assert!(!Command::PagePrev.enabled(c));
        assert!(Command::PageNext.enabled(c));
        c.page = 2;
        assert!(Command::PagePrev.enabled(c));
        assert!(!Command::PageNext.enabled(c));

        c.multi_page = false;
        c.page = 1;
        assert!(!Command::PagePrev.enabled(c));
        assert!(!Command::PageNext.enabled(c));
    }

    #[test]
    fn command_order_matches_the_v11_table() {
        assert_eq!(Command::ALL[3], Command::PagePrev);
        assert_eq!(Command::ALL[4], Command::PageNext);
        assert_eq!(Command::ALL[5], Command::ZoomIn);
        assert_eq!(Command::ALL[18], Command::PlayPause);
    }
}
