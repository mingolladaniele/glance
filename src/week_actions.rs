//! Phase 2b: edit window, context menu and keyboard in the Week view.
//!
//! Reads `Panel::week_boxes` / `Panel::week_geom`, mutates the model through
//! `EventStore` (`create`, `duplicate_event`, `delete_event`) and hands edit /
//! create requests to main via `Open`. Rendering uses the public `Prim` list
//! so the shared week layout code stays untouched.

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};

use crate::events::{EventStore, Scope};
use crate::ui::week::{WeekBox, WeekGeom, CONTENT_H};
use crate::ui::{rect, rgb, white, Color, Font, Gfx, Panel, Prim, TEXT};

pub const SLOT: u32 = 15;
pub const NEW_EVENT_MINUTES: u32 = 60;
pub const LAST_SLOT: u32 = 23 * 60 + 45;
pub const MENU_W: f32 = 175.0;
pub const MENU_PAD: f32 = 4.0;
pub const MENU_ITEM_H: f32 = 32.0;

const VK_TAB: u16 = 0x09;
const VK_RETURN: u16 = 0x0d;
const VK_SPACE: u16 = 0x20;
const VK_END: u16 = 0x23;
const VK_HOME: u16 = 0x24;
const VK_LEFT: u16 = 0x25;
const VK_UP: u16 = 0x26;
const VK_RIGHT: u16 = 0x27;
const VK_DOWN: u16 = 0x28;
const VK_DELETE: u16 = 0x2e;
const VK_ESCAPE: u16 = 0x1b;
const VK_APPS: u16 = 0x5d;
const VK_F10: u16 = 0x79;

const FOCUS_BLUE: u32 = 0x85d8ff;
const ACTION_BLUE: u32 = 0x92d8ff;
const MENU_BG: u32 = 0x29292a;
const DANGER: u32 = 0xffaaa3;

// ---------------------------------------------------------------------------
// Time math
// ---------------------------------------------------------------------------

/// Snap raw minutes to the nearest quarter hour, clamped to the last slot.
pub fn snap_slot(minutes: f32) -> u32 {
    let snapped = (minutes / SLOT as f32).round() * SLOT as f32;
    snapped.clamp(0.0, LAST_SLOT as f32) as u32
}

/// Range of a new event for a grid slot: one hour, shortened near midnight.
pub fn new_event_range(start: u32) -> (u32, u32) {
    let start = start.min(LAST_SLOT) / SLOT * SLOT;
    (start, (start + NEW_EVENT_MINUTES).min(1440))
}

/// Day and snapped start minute under `pos`, inside the timed grid only.
pub fn slot_at(geom: &WeekGeom, pos: (f32, f32)) -> Option<(i32, u32)> {
    let (x, y) = pos;
    if y < geom.vp_top || y >= geom.vp_top + geom.vp_h {
        return None;
    }
    let day = geom.day_at(x)?;
    Some((day, snap_slot(geom.minutes_at(y))))
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Edit,
    Duplicate,
    Delete,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Action::Edit => "Edit",
            Action::Duplicate => "Duplicate",
            Action::Delete => "Delete",
        }
    }

    pub fn shortcut(self) -> &'static str {
        match self {
            Action::Edit => "Enter",
            Action::Duplicate => "",
            Action::Delete => "Del",
        }
    }
}

/// Actions offered for an event; read-only events only expose Duplicate.
pub fn menu_items(readonly: bool) -> Vec<Action> {
    if readonly {
        vec![Action::Duplicate]
    } else {
        vec![Action::Edit, Action::Duplicate, Action::Delete]
    }
}

#[derive(Clone, Debug)]
pub struct Menu {
    pub id: String,
    pub items: Vec<Action>,
    pub focus: usize,
    pub rect: D2D_RECT_F,
}

impl Menu {
    pub fn item_rect(&self, i: usize) -> D2D_RECT_F {
        let top = self.rect.top + MENU_PAD + i as f32 * MENU_ITEM_H;
        rect(
            self.rect.left + MENU_PAD,
            top,
            self.rect.right - MENU_PAD,
            top + MENU_ITEM_H,
        )
    }

    pub fn item_at(&self, pos: (f32, f32)) -> Option<usize> {
        (0..self.items.len()).find(|&i| inside(self.item_rect(i), pos))
    }
}

/// Placement of a context menu of `items` rows anchored at `anchor`, clamped
/// inside a `panel_w` x `panel_h` panel.
pub fn menu_rect(anchor: (f32, f32), items: usize, panel_w: f32, panel_h: f32) -> D2D_RECT_F {
    let w = MENU_W;
    let h = MENU_PAD * 2.0 + items as f32 * MENU_ITEM_H;
    let x = anchor.0.clamp(5.0, (panel_w - 5.0 - w).max(5.0)).floor();
    let y = anchor.1.clamp(5.0, (panel_h - 5.0 - h).max(5.0)).floor();
    rect(x, y, x + w, y + h)
}

#[derive(Clone, Debug)]
pub struct ScopeDialog {
    pub id: String,
    pub title: String,
    pub focus: usize,
    pub rect: D2D_RECT_F,
    pub buttons: [D2D_RECT_F; 3],
}

#[derive(Clone, Debug)]
pub enum Open {
    Edit { id: String, day: i32 },
    New { day: i32, start: u32 },
}

#[derive(Clone)]
pub struct Undo {
    pub store: EventStore,
}

#[derive(Default)]
pub struct State {
    pub sel: Option<String>,
    pub menu: Option<Menu>,
    pub dialog: Option<ScopeDialog>,
    pub status: Option<String>,
    pub undo: Option<Undo>,
    pub undo_rect: Option<D2D_RECT_F>,
    pub open: Option<Open>,
    pending: Option<EventStore>,
}

/// Request made by the last action (open edit window / create dialog).
pub fn take_open(panel: &mut Panel) -> Option<Open> {
    panel.week_ui.open.take()
}

/// Snapshot taken before the event form mutates the store.
pub fn form_before(panel: &mut Panel) {
    panel.week_ui.pending = Some(panel.events.clone());
}

/// Close a form edit made in week mode: show the status toast with Undo.
pub fn form_after(panel: &mut Panel, text: &str, id: Option<&str>) {
    let Some(store) = panel.week_ui.pending.take() else {
        return;
    };
    panel.week_ui.undo = Some(Undo { store });
    panel.week_ui.status = Some(text.to_string());
    match id {
        Some(id) => {
            panel.week_ui.sel = Some(id.to_string());
            scroll_into_view(panel, id);
        }
        None => clear_missing_sel(panel),
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn inside(r: D2D_RECT_F, pos: (f32, f32)) -> bool {
    pos.0 >= r.left && pos.0 < r.right && pos.1 >= r.top && pos.1 < r.bottom
}

fn hovered(panel: &Panel, r: D2D_RECT_F) -> bool {
    panel.mouse.is_some_and(|m| inside(r, m))
}

fn box_at(panel: &Panel, pos: (f32, f32)) -> Option<WeekBox> {
    panel
        .week_boxes
        .iter()
        .rev()
        .find(|b| b.contains(pos.0, pos.1))
        .cloned()
}

fn in_grid(panel: &Panel, pos: (f32, f32)) -> bool {
    let g = &panel.week_geom;
    g.day_at(pos.0).is_some() && pos.1 >= g.vp_top && pos.1 < g.vp_top + g.vp_h
}

fn clear_missing_sel(panel: &mut Panel) {
    let Some(sel) = panel.week_ui.sel.clone() else {
        return;
    };
    let from_store = panel.mock || !panel.events.all().is_empty();
    let exists = if from_store {
        panel.events.get(&sel).is_some()
    } else {
        panel.week_boxes.iter().any(|b| b.id == sel)
    };
    if !exists {
        panel.week_ui.sel = None;
    }
}

fn scroll_into_view(panel: &mut Panel, id: &str) {
    let Some(e) = panel.events.get(id) else {
        return;
    };
    if e.all_day {
        return;
    }
    let g = panel.week_geom;
    if g.vp_h <= 0.0 {
        return;
    }
    let cy = g.content_y(e.start as f32);
    let scroll = panel.week_scroll;
    let bottom = cy + if e.end - e.start > 30 { 28.0 } else { 18.0 };
    if cy < scroll || bottom > scroll + g.vp_h {
        let max = (CONTENT_H - g.vp_h).max(0.0);
        panel.week_scroll = (cy - 80.0).clamp(0.0, max);
    }
}

fn finish_change(panel: &mut Panel, store: EventStore, text: &str) {
    panel.week_ui.undo = Some(Undo { store });
    panel.week_ui.status = Some(text.to_string());
}

fn undo(panel: &mut Panel) {
    if let Some(u) = panel.week_ui.undo.take() {
        panel.events = u.store;
        panel.week_ui.status = None;
        panel.week_ui.undo_rect = None;
        clear_missing_sel(panel);
    }
}

fn duplicate(panel: &mut Panel, id: &str) {
    let snap = panel.events.clone();
    if let Ok(new_id) = panel.events.duplicate_event(id) {
        finish_change(panel, snap, "Duplicated");
        scroll_into_view(panel, &new_id);
        panel.week_ui.sel = Some(new_id);
    }
}

fn begin_delete(panel: &mut Panel, id: &str) {
    let Some(e) = panel.events.get(id).cloned() else {
        return;
    };
    if e.readonly {
        return;
    }
    if e.series.is_some() {
        panel.week_ui.dialog = Some(ScopeDialog {
            id: e.id.clone(),
            title: e.title.clone(),
            focus: 0,
            rect: rect(0.0, 0.0, 0.0, 0.0),
            buttons: [rect(0.0, 0.0, 0.0, 0.0); 3],
        });
        return;
    }
    delete_now(panel, id, Scope::This);
}

fn delete_now(panel: &mut Panel, id: &str, scope: Scope) {
    let snap = panel.events.clone();
    if panel.events.delete_event(id, scope).is_ok() {
        finish_change(panel, snap, "Deleted");
        if panel.week_ui.sel.as_deref() == Some(id) {
            panel.week_ui.sel = None;
        } else {
            clear_missing_sel(panel);
        }
    }
}

fn confirm_dialog(panel: &mut Panel, choice: usize) {
    let Some(d) = panel.week_ui.dialog.take() else {
        return;
    };
    match choice {
        0 => {}
        1 => {
            let snap = panel.events.clone();
            if panel.events.delete_event(&d.id, Scope::This).is_ok() {
                finish_change(panel, snap, "Deleted");
                if panel.week_ui.sel.as_deref() == Some(d.id.as_str()) {
                    panel.week_ui.sel = None;
                }
            }
        }
        _ => {
            let snap = panel.events.clone();
            if panel.events.delete_event(&d.id, Scope::Series).is_ok() {
                finish_change(panel, snap, "Deleted");
                if panel.week_ui.sel.as_deref() == Some(d.id.as_str()) {
                    panel.week_ui.sel = None;
                }
            }
        }
    }
}

fn open_edit(panel: &mut Panel, id: &str, box_day: Option<i32>) {
    let event = panel.events.get(id);
    if event.is_some_and(|e| e.readonly) {
        return;
    }
    let day = event
        .map(|e| e.day)
        .or(box_day)
        .or_else(|| panel.week_boxes.iter().find(|b| b.id == id).map(|b| b.day));
    if let Some(day) = day {
        panel.week_ui.open = Some(Open::Edit {
            id: id.to_string(),
            day,
        });
    }
}

fn run_action(panel: &mut Panel, action: Action, id: &str) {
    match action {
        Action::Edit => open_edit(panel, id, None),
        Action::Duplicate => duplicate(panel, id),
        Action::Delete => begin_delete(panel, id),
    }
}

fn event_readonly(panel: &Panel, id: &str) -> bool {
    match panel.events.get(id) {
        Some(e) => e.readonly,
        None => panel
            .week_boxes
            .iter()
            .find(|b| b.id == id)
            .is_some_and(|b| b.readonly),
    }
}

fn open_menu(panel: &mut Panel, id: &str, anchor: (f32, f32)) {
    let readonly = event_readonly(panel, id);
    let items = menu_items(readonly);
    let r = menu_rect(anchor, items.len(), panel.width(), panel.height.max(0.0));
    panel.week_ui.menu = Some(Menu {
        id: id.to_string(),
        items,
        focus: 0,
        rect: r,
    });
}

// ---------------------------------------------------------------------------
// Keyboard navigation
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct NavItem {
    pub id: String,
    pub day: i32,
    pub all_day: bool,
    pub start: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Nav {
    Next,
    Prev,
    DayUp,
    DayDown,
}

/// Events of the visible week in reading order (day, all-day first, start).
pub fn nav_items(panel: &Panel) -> Vec<NavItem> {
    let ws = panel.week_geom.week_start;
    let mut v: Vec<NavItem> = panel
        .week_boxes
        .iter()
        .filter(|b| b.day >= ws && b.day < ws + 7)
        .map(|b| NavItem {
            id: b.id.clone(),
            day: b.day,
            all_day: b.all_day,
            start: b.start,
        })
        .collect();
    v.sort_by(|a, b| {
        a.day
            .cmp(&b.day)
            .then((!a.all_day).cmp(&!b.all_day))
            .then(a.start.cmp(&b.start))
            .then(a.id.cmp(&b.id))
    });
    v.dedup_by(|a, b| a.id == b.id);
    v
}

/// Next selection after a navigation key. With nothing selected, `Prev` jumps
/// to the last event and every other key to the first.
pub fn step(items: &[NavItem], current: Option<&str>, nav: Nav) -> Option<String> {
    if items.is_empty() {
        return None;
    }
    let len = items.len();
    let idx = current.and_then(|id| items.iter().position(|i| i.id == id));
    match nav {
        Nav::Next => {
            let i = match idx {
                Some(i) => (i + 1) % len,
                None => 0,
            };
            Some(items[i].id.clone())
        }
        Nav::Prev => {
            let i = match idx {
                Some(i) => (i + len - 1) % len,
                None => len - 1,
            };
            Some(items[i].id.clone())
        }
        Nav::DayDown => {
            let Some(i) = idx else {
                return Some(items[0].id.clone());
            };
            let day = items[i].day;
            let next = items
                .iter()
                .skip(i + 1)
                .find(|x| x.day == day)
                .map(|x| x.id.clone());
            Some(next.unwrap_or_else(|| items[i].id.clone()))
        }
        Nav::DayUp => {
            let Some(i) = idx else {
                return Some(items[0].id.clone());
            };
            let day = items[i].day;
            let prev = items
                .iter()
                .take(i)
                .rev()
                .find(|x| x.day == day)
                .map(|x| x.id.clone());
            Some(prev.unwrap_or_else(|| items[i].id.clone()))
        }
    }
}

fn shift_down() -> bool {
    unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 }
}

fn select(panel: &mut Panel, id: Option<String>) {
    if let Some(id) = id {
        panel.week_ui.sel = Some(id.clone());
        scroll_into_view(panel, &id);
    }
}

fn key_menu(panel: &mut Panel, vk: u16) -> bool {
    let Some(menu) = panel.week_ui.menu.clone() else {
        return false;
    };
    let n = menu.items.len();
    if n == 0 {
        panel.week_ui.menu = None;
        return true;
    }
    match vk {
        VK_ESCAPE | VK_TAB => panel.week_ui.menu = None,
        VK_DOWN => {
            if let Some(m) = panel.week_ui.menu.as_mut() {
                m.focus = (m.focus + 1).min(n - 1);
            }
        }
        VK_UP => {
            if let Some(m) = panel.week_ui.menu.as_mut() {
                m.focus = m.focus.saturating_sub(1);
            }
        }
        VK_HOME => {
            if let Some(m) = panel.week_ui.menu.as_mut() {
                m.focus = 0;
            }
        }
        VK_END => {
            if let Some(m) = panel.week_ui.menu.as_mut() {
                m.focus = n - 1;
            }
        }
        VK_RETURN | VK_SPACE => {
            let action = menu.items[menu.focus.min(n - 1)];
            panel.week_ui.menu = None;
            run_action(panel, action, &menu.id);
        }
        _ => {}
    }
    true
}

fn key_dialog(panel: &mut Panel, vk: u16) -> bool {
    let Some(d) = panel.week_ui.dialog.as_ref() else {
        return false;
    };
    let n = 3usize;
    let focus = d.focus.min(n - 1);
    match vk {
        VK_ESCAPE => {
            panel.week_ui.dialog = None;
        }
        VK_LEFT | VK_UP => {
            if let Some(d) = panel.week_ui.dialog.as_mut() {
                d.focus = (focus + n - 1) % n;
            }
        }
        VK_RIGHT | VK_DOWN | VK_TAB => {
            if let Some(d) = panel.week_ui.dialog.as_mut() {
                d.focus = (focus + 1) % n;
            }
        }
        VK_RETURN | VK_SPACE => confirm_dialog(panel, focus),
        _ => {}
    }
    true
}

// ---------------------------------------------------------------------------
// Pointer
// ---------------------------------------------------------------------------

/// Click inside the week panel (called before any default hit handling).
/// Returns false when the click belongs to the header chrome.
pub fn click(panel: &mut Panel, pos: (f32, f32)) -> bool {
    if panel.week_ui.dialog.is_some() {
        let choice = panel
            .week_ui
            .dialog
            .as_ref()
            .and_then(|d| d.buttons.iter().position(|b| inside(*b, pos)));
        if let Some(i) = choice {
            confirm_dialog(panel, i);
        } else if panel
            .week_ui
            .dialog
            .as_ref()
            .is_some_and(|d| d.rect.right > d.rect.left && inside(d.rect, pos))
        {
            // Clicks inside the dialog body do nothing but stay modal.
        }
        return true;
    }
    if let Some(menu) = panel.week_ui.menu.clone() {
        if let Some(i) = menu.item_at(pos) {
            panel.week_ui.menu = None;
            let action = menu.items[i];
            run_action(panel, action, &menu.id);
            return true;
        }
        panel.week_ui.menu = None;
    }
    if let Some(btn) = panel.week_ui.undo_rect {
        if inside(btn, pos) {
            undo(panel);
            return true;
        }
    }
    if let Some(b) = box_at(panel, pos) {
        panel.week_ui.sel = Some(b.id);
        return true;
    }
    if in_grid(panel, pos) {
        panel.week_ui.sel = None;
        return true;
    }
    false
}

/// Double click inside the week panel: open the editor for an event or
/// request a new event in the empty slot.
pub fn double_click(panel: &mut Panel, pos: (f32, f32)) -> bool {
    if panel.week_ui.dialog.is_some() {
        return true;
    }
    if panel.week_ui.menu.is_some() {
        panel.week_ui.menu = None;
    }
    if let Some(b) = box_at(panel, pos) {
        panel.week_ui.sel = Some(b.id.clone());
        open_edit(panel, &b.id, Some(b.day));
        return true;
    }
    let Some((day, start)) = slot_at(&panel.week_geom, pos) else {
        return false;
    };
    panel.week_ui.sel = None;
    panel.week_ui.open = Some(Open::New { day, start });
    true
}

/// Context menu request. `pos` is the pointer position in panel space; `None`
/// anchors on the keyboard selection (Shift+F10 / context key).
pub fn context_menu(panel: &mut Panel, pos: Option<(f32, f32)>) -> bool {
    if panel.week_ui.dialog.is_some() {
        return false;
    }
    if let Some(pos) = pos {
        if panel.week_ui.menu.is_some() {
            panel.week_ui.menu = None;
        }
        let Some(b) = box_at(panel, pos) else {
            return false;
        };
        panel.week_ui.sel = Some(b.id.clone());
        open_menu(panel, &b.id, (pos.0 + 4.0, pos.1 + 4.0));
        return true;
    }
    let Some(sel) = panel.week_ui.sel.clone() else {
        return false;
    };
    let Some(b) = panel.week_boxes.iter().find(|b| b.id == sel).cloned() else {
        return false;
    };
    let anchor = (b.rect.left + 12.0, b.rect.bottom + 2.0);
    open_menu(panel, &sel, anchor);
    true
}

/// Close transient overlays when the panel loses focus or scrolls.
pub fn dismiss(panel: &mut Panel) {
    panel.week_ui.menu = None;
}

// ---------------------------------------------------------------------------
// Keyboard
// ---------------------------------------------------------------------------

/// Week keyboard handling (`vk` is a Win32 virtual key). True when consumed.
pub fn key(panel: &mut Panel, vk: u16) -> bool {
    if key_menu(panel, vk) || key_dialog(panel, vk) {
        return true;
    }
    let shift = shift_down();
    match vk {
        VK_ESCAPE => {
            if panel.week_ui.sel.is_some() {
                panel.week_ui.sel = None;
                return true;
            }
            false
        }
        VK_TAB => {
            let items = nav_items(panel);
            let nav = if shift { Nav::Prev } else { Nav::Next };
            let next = step(&items, panel.week_ui.sel.as_deref(), nav);
            if next.is_none() {
                return false;
            }
            select(panel, next);
            true
        }
        VK_RIGHT | VK_LEFT | VK_DOWN | VK_UP => {
            let items = nav_items(panel);
            if items.is_empty() {
                return false;
            }
            let nav = match vk {
                VK_RIGHT => Nav::Next,
                VK_LEFT => Nav::Prev,
                VK_DOWN => Nav::DayDown,
                _ => Nav::DayUp,
            };
            let next = step(&items, panel.week_ui.sel.as_deref(), nav);
            select(panel, next);
            true
        }
        VK_RETURN => {
            let Some(id) = panel.week_ui.sel.clone() else {
                return false;
            };
            let day = panel
                .events
                .get(&id)
                .map(|e| e.day)
                .or_else(|| panel.week_boxes.iter().find(|b| b.id == id).map(|b| b.day));
            if day.is_none() {
                return false;
            }
            open_edit(panel, &id, day);
            true
        }
        VK_DELETE => {
            let Some(id) = panel.week_ui.sel.clone() else {
                return false;
            };
            if event_readonly(panel, &id) {
                return true;
            }
            begin_delete(panel, &id);
            true
        }
        VK_APPS => {
            if panel.week_ui.sel.is_none() {
                return false;
            }
            context_menu(panel, None)
        }
        VK_F10 if shift => {
            if panel.week_ui.sel.is_none() {
                return false;
            }
            context_menu(panel, None)
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Rendering (pushed onto the panel prim list after the week layout)
// ---------------------------------------------------------------------------

fn push_text(panel: &mut Panel, r: D2D_RECT_F, s: &str, f: Font, c: Color, right: bool) {
    panel.push_prim(Prim::Text {
        r,
        s: s.to_string(),
        f,
        c,
        right,
        strike: false,
    });
}

fn ring(panel: &mut Panel, r: D2D_RECT_F, radius: f32) {
    let c = rgb(FOCUS_BLUE, 1.0);
    panel.push_prim(Prim::Stroke(r, radius, c));
    panel.push_prim(Prim::Stroke(
        rect(r.left + 1.0, r.top + 1.0, r.right - 1.0, r.bottom - 1.0),
        (radius - 1.0).max(1.0),
        c,
    ));
}

/// Status toast with Undo in the header, right of the date title.
pub fn draw_status(panel: &mut Panel, gfx: &Gfx, right: f32) {
    let Some(status) = panel.week_ui.status.clone() else {
        panel.week_ui.undo_rect = None;
        return;
    };
    let label = format!("{status} ·");
    let lw = gfx.measure(Font::Small, &label);
    let uw = gfx.measure(Font::Small, "Undo");
    let btn_w = (uw + 16.0).max(28.0);
    let btn = rect(right - btn_w, 10.0, right, 38.0);
    panel.week_ui.undo_rect = Some(btn);
    push_text(
        panel,
        rect(btn.left - lw - 3.0, 10.0, btn.left - 3.0, 38.0),
        &label,
        Font::Small,
        white(221.0 / 255.0),
        true,
    );
    if hovered(panel, btn) {
        panel.push_prim(Prim::Fill(btn, 4.0, white(0.07)));
    }
    push_text(
        panel,
        rect(btn.left + 8.0, 10.0, btn.right - 8.0, 38.0),
        "Undo",
        Font::Small,
        rgb(ACTION_BLUE, 1.0),
        false,
    );
}

fn draw_menu(panel: &mut Panel, menu: &Menu) {
    let r = menu.rect;
    panel.push_prim(Prim::Fill(r, 7.0, rgb(MENU_BG, 1.0)));
    panel.push_prim(Prim::Stroke(r, 7.0, white(37.0 / 255.0)));
    let n = menu.items.len();
    let hover_idx = (0..n).find(|&i| hovered(panel, menu.item_rect(i)));
    let active = hover_idx.unwrap_or(menu.focus.min(n.saturating_sub(1)));
    for (i, action) in menu.items.iter().enumerate() {
        let ir = menu.item_rect(i);
        let last = n > 1 && i + 1 == n;
        if last {
            panel.push_prim(Prim::Fill(
                rect(ir.left, ir.top, ir.right, ir.top + 1.0),
                0.0,
                white(17.0 / 255.0),
            ));
        }
        if i == active {
            panel.push_prim(Prim::Fill(ir, 4.0, white(16.0 / 255.0)));
            ring(panel, ir, 4.0);
        }
        let color: Color = if last { rgb(DANGER, 1.0) } else { TEXT };
        push_text(
            panel,
            rect(ir.left + 12.0, ir.top, ir.right - 44.0, ir.bottom),
            action.label(),
            Font::Body,
            color,
            false,
        );
        let code = action.shortcut();
        if !code.is_empty() {
            push_text(
                panel,
                rect(ir.right - 44.0, ir.top, ir.right - 12.0, ir.bottom),
                code,
                Font::Small,
                white(0.6),
                true,
            );
        }
    }
}

const DIALOG_LABELS: [&str; 3] = ["Cancel", "This event", "All events"];

fn dialog_widths(gfx: &Gfx) -> [f32; 3] {
    let mut out = [0.0f32; 3];
    for (i, l) in DIALOG_LABELS.iter().enumerate() {
        out[i] = (gfx.measure(Font::Small, l) + 16.0).max(28.0);
    }
    out
}

fn draw_dialog(panel: &mut Panel, gfx: &Gfx) {
    let Some(mut d) = panel.week_ui.dialog.clone() else {
        return;
    };
    let w = panel.width();
    let h = panel.height.max(0.0);
    panel.push_prim(Prim::Fill(rect(0.0, 0.0, w, h), 0.0, [0.0, 0.0, 0.0, 0.33]));
    let widths = dialog_widths(gfx);
    let row_w: f32 = widths.iter().sum::<f32>() + 6.0 * 2.0;
    let box_w = (row_w + 28.0).max(240.0);
    let box_h = 112.0;
    let left = ((w - box_w) / 2.0).floor().max(0.0);
    let top = ((h - box_h) / 2.0).floor().max(0.0);
    let box_r = rect(left, top, left + box_w, top + box_h);
    d.rect = box_r;
    panel.push_prim(Prim::Fill(box_r, 8.0, rgb(MENU_BG, 1.0)));
    panel.push_prim(Prim::Stroke(box_r, 8.0, white(0.16)));
    push_text(
        panel,
        rect(left + 16.0, top + 10.0, left + box_w - 16.0, top + 34.0),
        "Delete recurring event?",
        Font::BodyBold,
        TEXT,
        false,
    );
    push_text(
        panel,
        rect(left + 16.0, top + 36.0, left + box_w - 16.0, top + 56.0),
        &d.title,
        Font::Small,
        white(0.73),
        false,
    );
    let mut x = left + 16.0;
    for i in 0..3 {
        let br = rect(x, top + box_h - 40.0, x + widths[i], top + box_h - 12.0);
        d.buttons[i] = br;
        x += widths[i] + 6.0;
        let on = d.focus == i || hovered(panel, br);
        if on {
            panel.push_prim(Prim::Fill(br, 4.0, white(16.0 / 255.0)));
        }
        if d.focus == i {
            ring(panel, br, 4.0);
        }
        push_text(
            panel,
            rect(br.left + 8.0, br.top, br.right - 8.0, br.bottom),
            DIALOG_LABELS[i],
            Font::Small,
            rgb(ACTION_BLUE, 1.0),
            false,
        );
    }
    panel.week_ui.dialog = Some(d);
}

/// Overlay pass called at the end of the week build: selection ring, context
/// menu and scope dialog, on top of the event blocks.
pub fn draw(panel: &mut Panel, gfx: &Gfx) {
    let sel_rect = panel
        .week_ui
        .sel
        .as_ref()
        .and_then(|sel| panel.week_boxes.iter().find(|b| &b.id == sel))
        .map(|b| b.rect);
    if let Some(r) = sel_rect {
        ring(panel, r, 4.0);
    }
    if let Some(menu) = panel.week_ui.menu.clone() {
        draw_menu(panel, &menu);
    }
    if panel.week_ui.dialog.is_some() {
        draw_dialog(panel, gfx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::week::DEFAULT_SCROLL;
    use crate::ui::ViewMode;

    fn panel() -> Panel {
        let mut p = Panel::default();
        p.mock = true;
        p.mode = ViewMode::Week;
        p.events = crate::mock::store();
        p.today = crate::mock::monday() + 1;
        p.day = p.today;
        p.now = 675;
        p.height = 640.0;
        p.week_scroll = DEFAULT_SCROLL;
        p.week_geom = WeekGeom {
            week_start: crate::mock::monday(),
            ..WeekGeom::default()
        };
        p
    }

    fn geom_at(scroll: f32) -> WeekGeom {
        WeekGeom {
            week_start: 100,
            scroll,
            ..WeekGeom::default()
        }
    }

    fn add_box(
        p: &mut Panel,
        id: &str,
        day: i32,
        all_day: bool,
        start: u32,
        end: u32,
        r: D2D_RECT_F,
    ) {
        p.week_boxes.push(WeekBox {
            rect: r,
            id: id.to_string(),
            day,
            all_day,
            readonly: false,
            start,
            end,
        });
    }

    #[test]
    fn snap_slot_rounds_to_quarter_hours() {
        assert_eq!(snap_slot(0.0), 0);
        assert_eq!(snap_slot(7.4), 0);
        assert_eq!(snap_slot(7.5), 15);
        assert_eq!(snap_slot(599.9), 600);
        assert_eq!(snap_slot(675.0), 675);
        assert_eq!(snap_slot(683.0), 690);
        assert_eq!(snap_slot(-20.0), 0);
        assert_eq!(snap_slot(1500.0), LAST_SLOT);
    }

    #[test]
    fn new_event_range_is_one_hour_and_shortened_at_midnight() {
        assert_eq!(new_event_range(600), (600, 660));
        assert_eq!(new_event_range(0), (0, 60));
        assert_eq!(new_event_range(1380), (1380, 1440));
        assert_eq!(new_event_range(1410), (1410, 1440));
        assert_eq!(new_event_range(1425), (1425, 1440));
        assert_eq!(new_event_range(1440), (1425, 1440));
        assert_eq!(new_event_range(9999), (LAST_SLOT, 1440));
    }

    #[test]
    fn slot_at_maps_pointer_to_day_and_quarter_hour() {
        let g = geom_at(DEFAULT_SCROLL);
        assert_eq!(slot_at(&g, (62.0, 200.0)), Some((100, 600)));
        assert_eq!(slot_at(&g, (62.0, 210.0)), Some((100, 615)));
        let x3 = g.col_x0 + g.col_w * 3.0 + 10.0;
        assert_eq!(slot_at(&g, (x3, 200.0)), Some((103, 600)));
        assert_eq!(slot_at(&g, (10.0, 200.0)), None);
        assert_eq!(slot_at(&g, (62.0, g.vp_top - 1.0)), None);
        assert_eq!(slot_at(&g, (62.0, g.vp_top + g.vp_h)), None);
        let top = geom_at(0.0);
        assert_eq!(slot_at(&top, (62.0, top.vp_top + 8.0)), Some((100, 0)));
        let bottom = geom_at(CONTENT_H - g.vp_h);
        assert_eq!(
            slot_at(&bottom, (62.0, bottom.vp_top + bottom.vp_h - 1.0)),
            Some((100, LAST_SLOT))
        );
    }

    #[test]
    fn menu_rect_clamps_inside_panel() {
        let r = menu_rect((800.0, 620.0), 3, 840.0, 640.0);
        assert!(r.left >= 5.0 && r.right <= 835.0);
        assert!(r.top >= 5.0 && r.bottom <= 635.0);
        assert_eq!(r.right - r.left, MENU_W);
        assert_eq!(r.bottom - r.top, MENU_PAD * 2.0 + 3.0 * MENU_ITEM_H);
        let r = menu_rect((-20.0, -20.0), 3, 840.0, 640.0);
        assert_eq!((r.left, r.top), (5.0, 5.0));
        let r = menu_rect((500.0, 300.0), 1, 840.0, 640.0);
        assert_eq!((r.left, r.top), (500.0, 300.0));
        assert_eq!(r.bottom - r.top, MENU_PAD * 2.0 + MENU_ITEM_H);
    }

    #[test]
    fn menu_offers_duplicate_only_for_readonly_events() {
        assert_eq!(
            menu_items(false),
            vec![Action::Edit, Action::Duplicate, Action::Delete]
        );
        assert_eq!(menu_items(true), vec![Action::Duplicate]);
        let r = menu_rect((100.0, 100.0), 3, 840.0, 640.0);
        let menu = Menu {
            id: "a".into(),
            items: menu_items(false),
            focus: 0,
            rect: r,
        };
        let ir = menu.item_rect(1);
        assert_eq!(
            menu.item_at(((ir.left + ir.right) / 2.0, (ir.top + ir.bottom) / 2.0)),
            Some(1)
        );
        assert_eq!(menu.item_at((r.left - 2.0, r.top)), None);
    }

    fn nav_sample() -> Vec<NavItem> {
        vec![
            NavItem {
                id: "mon-a".into(),
                day: 100,
                all_day: false,
                start: 540,
            },
            NavItem {
                id: "mon-b".into(),
                day: 100,
                all_day: false,
                start: 600,
            },
            NavItem {
                id: "tue-all".into(),
                day: 101,
                all_day: true,
                start: 0,
            },
            NavItem {
                id: "tue-a".into(),
                day: 101,
                all_day: false,
                start: 510,
            },
            NavItem {
                id: "tue-b".into(),
                day: 101,
                all_day: false,
                start: 960,
            },
        ]
    }

    #[test]
    fn step_moves_through_events_in_reading_order() {
        let items = nav_sample();
        assert_eq!(step(&items, None, Nav::Next).as_deref(), Some("mon-a"));
        assert_eq!(step(&items, None, Nav::Prev).as_deref(), Some("tue-b"));
        assert_eq!(
            step(&items, Some("mon-b"), Nav::Next).as_deref(),
            Some("tue-all")
        );
        assert_eq!(
            step(&items, Some("mon-a"), Nav::Prev).as_deref(),
            Some("tue-b")
        );
        assert_eq!(
            step(&items, Some("tue-b"), Nav::Next).as_deref(),
            Some("mon-a")
        );
        assert_eq!(
            step(&items, Some("tue-b"), Nav::DayUp).as_deref(),
            Some("tue-a")
        );
        assert_eq!(
            step(&items, Some("tue-a"), Nav::DayUp).as_deref(),
            Some("tue-all")
        );
        assert_eq!(
            step(&items, Some("tue-all"), Nav::DayUp).as_deref(),
            Some("tue-all")
        );
        assert_eq!(
            step(&items, Some("tue-a"), Nav::DayDown).as_deref(),
            Some("tue-b")
        );
        assert_eq!(
            step(&items, Some("tue-b"), Nav::DayDown).as_deref(),
            Some("tue-b")
        );
        assert_eq!(
            step(&items, Some("gone"), Nav::Next).as_deref(),
            Some("mon-a")
        );
        assert_eq!(step(&[], None, Nav::Next), None);
    }

    #[test]
    fn context_menu_and_duplicate_with_undo() {
        let mut p = panel();
        let mon = crate::mock::monday();
        add_box(
            &mut p,
            "mock-product-sync",
            mon + 1,
            false,
            960,
            1005,
            rect(300.0, 300.0, 400.0, 340.0),
        );
        assert!(context_menu(&mut p, Some((320.0, 310.0))));
        assert_eq!(p.week_ui.sel.as_deref(), Some("mock-product-sync"));
        let menu = p.week_ui.menu.clone().unwrap();
        assert_eq!(
            menu.items,
            vec![Action::Edit, Action::Duplicate, Action::Delete]
        );
        let before = p.events.all().len();
        let ir = menu.item_rect(1);
        let center = ((ir.left + ir.right) / 2.0, (ir.top + ir.bottom) / 2.0);
        assert!(click(&mut p, center));
        assert!(p.week_ui.menu.is_none());
        assert_eq!(p.events.all().len(), before + 1);
        assert_eq!(p.week_ui.status.as_deref(), Some("Duplicated"));
        let new_id = p.week_ui.sel.clone().unwrap();
        let copy = p.events.get(&new_id).unwrap();
        assert_eq!(copy.title, "Product sync (copy)");
        assert_eq!(copy.day, mon + 1);
        assert_eq!((copy.start, copy.end), (960, 1005));
        add_box(
            &mut p,
            &new_id,
            mon + 1,
            false,
            960,
            1005,
            rect(300.0, 330.0, 400.0, 370.0),
        );
        p.week_ui.undo_rect = Some(rect(600.0, 10.0, 640.0, 38.0));
        assert!(click(&mut p, (610.0, 20.0)));
        assert_eq!(p.events.all().len(), before);
        assert!(p.events.get(&new_id).is_none());
        assert!(p.week_ui.status.is_none());
        assert!(p.week_ui.sel.is_none());
    }

    #[test]
    fn readonly_event_menu_only_duplicates_into_personal() {
        let mut p = panel();
        let mon = crate::mock::monday();
        add_box(
            &mut p,
            "mock-research",
            mon + 3,
            false,
            660,
            720,
            rect(200.0, 300.0, 300.0, 340.0),
        );
        assert!(context_menu(&mut p, Some((220.0, 310.0))));
        let menu = p.week_ui.menu.clone().unwrap();
        assert_eq!(menu.items, vec![Action::Duplicate]);
        assert!(key(&mut p, VK_DOWN));
        assert_eq!(p.week_ui.menu.as_ref().unwrap().focus, 0);
        assert!(key(&mut p, VK_RETURN));
        let new_id = p.week_ui.sel.clone().unwrap();
        let copy = p.events.get(&new_id).unwrap();
        assert_eq!(copy.calendar, "Personal");
        assert!(!copy.readonly);
        assert_eq!(copy.title, "Research interviews (copy)");
        let after_dup = p.events.all().len();
        assert!(key(&mut p, VK_DELETE));
        assert_eq!(p.events.all().len(), after_dup - 1);
        assert!(p.events.get(&new_id).is_none());
        assert!(p.week_ui.dialog.is_none());
        assert_eq!(p.week_ui.status.as_deref(), Some("Deleted"));
    }

    #[test]
    fn edit_menu_action_requests_open() {
        let mut p = panel();
        let mon = crate::mock::monday();
        add_box(
            &mut p,
            "mock-product-sync",
            mon + 1,
            false,
            960,
            1005,
            rect(300.0, 300.0, 400.0, 340.0),
        );
        assert!(context_menu(&mut p, Some((320.0, 310.0))));
        let ir = p.week_ui.menu.as_ref().unwrap().item_rect(0);
        assert!(click(
            &mut p,
            ((ir.left + ir.right) / 2.0, (ir.top + ir.bottom) / 2.0)
        ));
        match take_open(&mut p) {
            Some(Open::Edit { id, day }) => {
                assert_eq!(id, "mock-product-sync");
                assert_eq!(day, mon + 1);
            }
            other => panic!("expected edit request, got {other:?}"),
        }
    }

    #[test]
    fn delete_recurring_asks_scope_and_series_removes_every_occurrence() {
        let mut p = panel();
        let mon = crate::mock::monday();
        add_box(
            &mut p,
            "mock-standup-w1-tue",
            mon + 1,
            false,
            510,
            540,
            rect(200.0, 150.0, 300.0, 180.0),
        );
        let before = p.events.all().len();
        assert!(context_menu(&mut p, Some((220.0, 160.0))));
        let ir = p.week_ui.menu.as_ref().unwrap().item_rect(2);
        assert!(click(
            &mut p,
            ((ir.left + ir.right) / 2.0, (ir.top + ir.bottom) / 2.0)
        ));
        assert_eq!(p.events.all().len(), before);
        let d = p.week_ui.dialog.clone().unwrap();
        assert_eq!(d.title, "Team stand-up");
        assert!(key(&mut p, VK_ESCAPE));
        assert!(p.week_ui.dialog.is_none());
        assert_eq!(p.events.all().len(), before);

        assert!(context_menu(&mut p, Some((220.0, 160.0))));
        let ir = p.week_ui.menu.as_ref().unwrap().item_rect(2);
        assert!(click(
            &mut p,
            ((ir.left + ir.right) / 2.0, (ir.top + ir.bottom) / 2.0)
        ));
        assert!(key(&mut p, VK_RIGHT));
        assert_eq!(p.week_ui.dialog.as_ref().unwrap().focus, 1);
        assert!(key(&mut p, VK_RIGHT));
        assert_eq!(p.week_ui.dialog.as_ref().unwrap().focus, 2);
        assert!(key(&mut p, VK_RETURN));
        assert!(p.week_ui.dialog.is_none());
        assert_eq!(p.events.all().len(), before - 3);
        assert!(p.events.get("mock-standup-w1-tue").is_none());
        assert!(p.events.get("mock-standup-w2").is_none());
        assert!(p.events.get("mock-standup-w3").is_none());
        assert_eq!(p.week_ui.status.as_deref(), Some("Deleted"));
        undo(&mut p);
        assert_eq!(p.events.all().len(), before);
        assert!(p.events.get("mock-standup-w2").is_some());
    }

    #[test]
    fn delete_recurring_this_event_keeps_other_occurrences() {
        let mut p = panel();
        let mon = crate::mock::monday();
        add_box(
            &mut p,
            "mock-standup-w1-tue",
            mon + 1,
            false,
            510,
            540,
            rect(200.0, 150.0, 300.0, 180.0),
        );
        let before = p.events.all().len();
        assert!(context_menu(&mut p, Some((220.0, 160.0))));
        let ir = p.week_ui.menu.as_ref().unwrap().item_rect(2);
        assert!(click(
            &mut p,
            ((ir.left + ir.right) / 2.0, (ir.top + ir.bottom) / 2.0)
        ));
        assert!(key(&mut p, VK_RIGHT));
        assert!(key(&mut p, VK_RETURN));
        assert_eq!(p.events.all().len(), before - 1);
        assert!(p.events.get("mock-standup-w1-tue").is_none());
        assert!(p.events.get("mock-standup-w2").is_some());
        assert_eq!(p.week_ui.status.as_deref(), Some("Deleted"));
    }

    #[test]
    fn double_click_opens_edit_or_creates_in_empty_slot() {
        let mut p = panel();
        let mon = crate::mock::monday();
        add_box(
            &mut p,
            "mock-product-sync",
            mon + 1,
            false,
            960,
            1005,
            rect(300.0, 300.0, 400.0, 340.0),
        );
        assert!(double_click(&mut p, (320.0, 310.0)));
        match take_open(&mut p) {
            Some(Open::Edit { id, day }) => {
                assert_eq!(id, "mock-product-sync");
                assert_eq!(day, mon + 1);
            }
            other => panic!("expected edit, got {other:?}"),
        }
        p.week_boxes.clear();
        assert!(double_click(&mut p, (62.0, 200.0)));
        match take_open(&mut p) {
            Some(Open::New { day, start }) => {
                assert_eq!(day, mon);
                assert_eq!(start, 600);
                assert_eq!(new_event_range(start), (600, 660));
            }
            other => panic!("expected new event, got {other:?}"),
        }
        assert!(!double_click(&mut p, (10.0, 200.0)));
        assert!(!double_click(&mut p, (62.0, 20.0)));
        assert!(take_open(&mut p).is_none());
    }

    #[test]
    fn keyboard_selects_and_walks_events() {
        let mut p = panel();
        let mon = crate::mock::monday();
        add_box(
            &mut p,
            "a",
            mon,
            false,
            540,
            570,
            rect(60.0, 160.0, 160.0, 190.0),
        );
        add_box(
            &mut p,
            "b",
            mon,
            false,
            600,
            660,
            rect(60.0, 200.0, 160.0, 240.0),
        );
        add_box(
            &mut p,
            "c",
            mon + 1,
            true,
            0,
            1440,
            rect(170.0, 60.0, 270.0, 80.0),
        );
        assert!(key(&mut p, VK_TAB));
        assert_eq!(p.week_ui.sel.as_deref(), Some("a"));
        assert!(key(&mut p, VK_TAB));
        assert_eq!(p.week_ui.sel.as_deref(), Some("b"));
        assert!(key(&mut p, VK_RIGHT));
        assert_eq!(p.week_ui.sel.as_deref(), Some("c"));
        assert!(key(&mut p, VK_LEFT));
        assert_eq!(p.week_ui.sel.as_deref(), Some("b"));
        assert!(key(&mut p, VK_UP));
        assert_eq!(p.week_ui.sel.as_deref(), Some("a"));
        assert!(key(&mut p, VK_DOWN));
        assert_eq!(p.week_ui.sel.as_deref(), Some("b"));
        assert!(key(&mut p, VK_RETURN));
        match take_open(&mut p) {
            Some(Open::Edit { id, day }) => {
                assert_eq!(id, "b");
                assert_eq!(day, mon);
            }
            other => panic!("expected edit, got {other:?}"),
        }
        let total = p.events.all().len();
        assert!(key(&mut p, VK_DELETE));
        assert_eq!(p.events.all().len(), total);
        assert!(p.week_ui.dialog.is_none());
        assert!(key(&mut p, VK_ESCAPE));
        assert!(p.week_ui.sel.is_none());
        assert!(!key(&mut p, VK_ESCAPE));
        assert!(key(&mut p, VK_TAB));
        assert_eq!(p.week_ui.sel.as_deref(), Some("a"));
        p.week_boxes.clear();
        assert!(!key(&mut p, VK_TAB));
        assert!(!key(&mut p, VK_RIGHT));
    }

    #[test]
    fn keyboard_context_menu_opens_on_selection_and_cycles() {
        let mut p = panel();
        let mon = crate::mock::monday();
        add_box(
            &mut p,
            "mock-product-sync",
            mon + 1,
            false,
            960,
            1005,
            rect(300.0, 300.0, 400.0, 340.0),
        );
        assert!(!context_menu(&mut p, None));
        p.week_ui.sel = Some("mock-product-sync".into());
        assert!(context_menu(&mut p, None));
        let m = p.week_ui.menu.as_ref().unwrap();
        assert_eq!(m.focus, 0);
        assert!(m.rect.left >= 5.0 && m.rect.bottom <= 635.0);
        assert!(key(&mut p, VK_DOWN));
        assert_eq!(p.week_ui.menu.as_ref().unwrap().focus, 1);
        assert!(key(&mut p, VK_END));
        assert_eq!(p.week_ui.menu.as_ref().unwrap().focus, 2);
        assert!(key(&mut p, VK_HOME));
        assert_eq!(p.week_ui.menu.as_ref().unwrap().focus, 0);
        assert!(key(&mut p, VK_DOWN));
        assert!(key(&mut p, VK_RETURN));
        assert!(p.week_ui.menu.is_none());
        assert_eq!(p.week_ui.status.as_deref(), Some("Duplicated"));
        p.week_ui.sel = Some("mock-product-sync".into());
        assert!(context_menu(&mut p, None));
        assert!(key(&mut p, VK_TAB));
        assert!(p.week_ui.menu.is_none());
        assert!(take_open(&mut p).is_none());
    }

    #[test]
    fn click_empty_grid_clears_selection_and_header_clicks_pass_through() {
        let mut p = panel();
        let mon = crate::mock::monday();
        add_box(
            &mut p,
            "mock-product-sync",
            mon + 1,
            false,
            960,
            1005,
            rect(300.0, 300.0, 400.0, 340.0),
        );
        assert!(click(&mut p, (320.0, 310.0)));
        assert_eq!(p.week_ui.sel.as_deref(), Some("mock-product-sync"));
        assert!(click(&mut p, (62.0, 220.0)));
        assert!(p.week_ui.sel.is_none());
        assert!(!click(&mut p, (10.0, 20.0)));
    }

    #[test]
    fn form_after_sets_status_undo_and_selects_saved_event() {
        let mut p = panel();
        let before = p.events.all().len();
        form_before(&mut p);
        let id = p.events.create(crate::events::NewEvent {
            title: "New thing".into(),
            day: crate::mock::monday(),
            start: 600,
            end: 660,
            all_day: false,
            color: 0x4d8dff,
            calendar: "Work".into(),
            notes: String::new(),
        });
        form_after(&mut p, "Created", Some(&id));
        assert_eq!(p.events.all().len(), before + 1);
        assert_eq!(p.week_ui.status.as_deref(), Some("Created"));
        assert_eq!(p.week_ui.sel.as_deref(), Some(id.as_str()));
        undo(&mut p);
        assert_eq!(p.events.all().len(), before);
        assert!(p.events.get(&id).is_none());
        assert!(p.week_ui.sel.is_none());
        form_after(&mut p, "Saved", None);
        assert!(p.week_ui.status.is_none());
    }

    #[test]
    fn dismiss_closes_menu_only() {
        let mut p = panel();
        let mon = crate::mock::monday();
        add_box(
            &mut p,
            "mock-product-sync",
            mon + 1,
            false,
            960,
            1005,
            rect(300.0, 300.0, 400.0, 340.0),
        );
        assert!(context_menu(&mut p, Some((320.0, 310.0))));
        dismiss(&mut p);
        assert!(p.week_ui.menu.is_none());
        assert_eq!(p.week_ui.sel.as_deref(), Some("mock-product-sync"));
    }
}
