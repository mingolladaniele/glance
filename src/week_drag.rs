//! Phase 2a boundary: pointer drag, resize and cross-day move in the Week view.
//!
//! Owns only interaction state (gesture kind, origin, preview offset). Mutates
//! events through `EventStore` (`move_event`, `resize_event`) and reads layout
//! from `Panel::week_boxes` / `Panel::week_geom`, so the renderer stays untouched.
//! Main forwards `WM_LBUTTONDOWN`, `WM_MOUSEMOVE` and `WM_LBUTTONUP` here when
//! the panel is in `ViewMode::Week`. Phase 1 compiles the hooks as no-ops.

#![allow(dead_code)]

use crate::ui::Panel;

/// Pointer movement before a press becomes a drag (matches the prototype).
pub const DRAG_THRESHOLD: f32 = 3.0;
/// Grid snap in minutes for move and resize.
pub const SNAP_MINUTES: u32 = 15;

#[derive(Default, Debug)]
pub struct Drag {
    active: bool,
}

impl Drag {
    pub fn active(&self) -> bool {
        self.active
    }

    /// Arm a drag when `pos` is on an editable event or its top/bottom handle.
    /// Returns true when the press is consumed (phase 1: never).
    pub fn pointer_down(&mut self, _panel: &Panel, _pos: (f32, f32)) -> bool {
        false
    }

    /// Update the preview for an active drag; true means redraw needed.
    pub fn pointer_move(&mut self, _panel: &mut Panel, _pos: (f32, f32)) -> bool {
        false
    }

    /// Commit the drag through `EventStore`; true means the model changed.
    pub fn pointer_up(&mut self, _panel: &mut Panel, _pos: (f32, f32)) -> bool {
        self.active = false;
        false
    }

    pub fn cancel(&mut self) {
        self.active = false;
    }
}
