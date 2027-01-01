//! Pure-Rust `iced 0.14.0` (`tiny-skia` + `softbuffer`) offline NVIDIA VBIOS GUI editor.

pub mod file_browser;
pub mod memory_view;
pub mod modals;
pub mod scroll_coalesce;
pub mod state;
pub mod theme;
pub mod view;

pub use state::{
    filter_shortcut_event, ActiveModal, DialogPurpose, EditorApp, ImportModalState, MemoryUiState, Message,
    RowValidation, StatusTone, IMPORT_SUMMARY_HEIGHT, LIVE_DELAY_MS, WINDOW_HEIGHT, WINDOW_WIDTH,
};

use crate::arguments::GuiArgs;

/// Runs the standalone graphical editor window (760x920 default, pure CPU `tiny-skia` renderer).
pub fn run(args: GuiArgs) -> iced::Result {
    iced::application(
        move || EditorApp::boot(args.clone()),
        EditorApp::update,
        EditorApp::view,
    )
    .title(EditorApp::title)
    .theme(EditorApp::theme)
    .subscription(EditorApp::subscription)
    .window_size((WINDOW_WIDTH, WINDOW_HEIGHT))
    .run()
}
