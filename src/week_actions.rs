//! Phase 2b boundary: edit window, context menu and keyboard in the Week view.
//!
//! Owns menu/editor decisions for week events: clicking, double-click on an
//! empty slot, right-click menu, keyboard shortcuts and focus. It reads
//! `Panel::week_boxes` / `Panel::week_geom`, mutates the model through
//! `EventStore` (`update_event`, `create`, `duplicate_event`, `delete_event`)
//! and asks main to open the existing event form when needed. Phase 1 compiles
//! the hooks as no-ops.

use crate::ui::Panel;

/// Click inside the week grid (not on header chrome). True when consumed.
pub fn click(_panel: &mut Panel, _pos: (f32, f32)) -> bool {
    false
}

/// Double click inside the week grid: create an event in the empty slot.
pub fn double_click(_panel: &mut Panel, _pos: (f32, f32)) -> bool {
    false
}

/// Week-specific keyboard handling (`vk` is a Win32 virtual key). True when
/// the key was consumed and default navigation must be skipped.
pub fn key(_panel: &mut Panel, _vk: u16) -> bool {
    false
}
