//! The window and its parts.

pub mod bars;
pub mod chrome;
pub mod commands;
pub mod commenting;
pub mod coords;
pub mod dropdown;
pub mod field;
pub mod field_view;
pub mod list;
pub mod list_view;
pub mod menubar;
pub mod middle;
pub mod native;
pub mod notices;
pub mod panels;
pub mod paper;
pub mod paper_input;
pub mod paper_view;
pub mod rows;
pub mod searching;
pub mod selecting;
pub mod theme;
pub mod workspace;

/// Whether a failed request was only set aside for a newer one.
pub fn is_discarded(e: &str) -> bool {
    e == crate::engine::SKIPPED || e == crate::engine::STALE
}
