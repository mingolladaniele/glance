//! Phase 2a: pointer drag, resize and cross-day move in the Week view.
//!
//! Owns gesture state (pending press, active drag, recurring prompt, last undo
//! snapshot). It reads layout from `Panel::week_boxes` / `Panel::week_geom`,
//! writes the render state (`Panel::week_overlay`, `Panel::week_status`,
//! `Panel::week_prompt`) and commits through `EventStore::move_event` /
//! `EventStore::resize_event`. Main forwards `WM_LBUTTONDOWN`, `WM_MOUSEMOVE`,
//! `WM_LBUTTONUP`, `WM_TIMER` (edge scroll) and Escape here in week mode.

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::data::hm;
use crate::events::{EventStore, Scope};
use crate::ui::week::{
    event_height, lanes, short_weekday, LaneItem, WeekBox, WeekGeom, HOUR_H,
};
use crate::ui::Panel;

/// Pointer movement before a press becomes a drag (matches the prototype).
pub const DRAG_THRESHOLD: f32 = 3.0;
/// Grid snap in minutes for move and resize.
pub const SNAP_MINUTES: u32 = 15;
/// Shortest event a resize may produce.
pub const MIN_DURATION: u32 = 15;
/// Minutes in a day.
pub const DAY_MINUTES: u32 = 1440;
/// Blocks shorter than this keep the whole surface for their title, so they
/// move instead of offering resize handles (15-minute blocks are 10 px tall).
pub const MIN_HANDLE_H: f32 = 20.0;
/// Edge band that scrolls the grid while dragging (prototype: 24 px top, 27 px
/// bottom).
const EDGE_TOP: f32 = 24.0;
const EDGE_BOTTOM: f32 = 27.0;
/// Pixels scrolled per 16 ms tick while the pointer rests near an edge.
const EDGE_STEP: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragKind {
    Move,
    Start,
    End,
}

/// Everything the renderer needs to draw an active drag. Panel coordinates.
#[derive(Clone, Debug)]
pub struct Overlay {
    pub kind: DragKind,
    pub origin_id: String,
    /// Day the drop would land on.
    pub dest_day: i32,
    /// Snapped interval of the drop, minutes from midnight.
    pub a: u32,
    pub b: u32,
    pub all_day: bool,
    pub color: u32,
    pub title: String,
    /// Follow block: 1:1 with the pointer for moves, snapped for resizes.
    pub ghost: D2D_RECT_F,
    /// Dashed outline of the snapped slot, clipped to the viewport.
    pub target: D2D_RECT_F,
    /// Time readout shown next to the pointer.
    pub label: String,
    pub pointer: (f32, f32),
}

/// Recurring-event question ("This event" / "All events").
#[derive(Clone, Debug, PartialEq)]
pub struct Prompt {
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Debug)]
struct Gesture {
    kind: DragKind,
    id: String,
    title: String,
    color: u32,
    origin_rect: D2D_RECT_F,
    origin_day: i32,
    origin_start: u32,
    origin_end: u32,
    all_day: bool,
    press: (f32, f32),
    press_scroll: f32,
    started: bool,
    last: (f32, f32),
}

#[derive(Clone, Debug)]
struct Pending {
    kind: DragKind,
    id: String,
    day: i32,
    a: u32,
    b: u32,
    all_day: bool,
}

struct History {
    store: EventStore,
}

#[derive(Default)]
pub struct Drag {
    gesture: Option<Gesture>,
    pending: Option<Pending>,
    history: Option<History>,
}

// ---------------------------------------------------------------------------
// Time math (pure, unit tested below)
// ---------------------------------------------------------------------------

/// Snap a minute value to the nearest 15 minutes (prototype `Math.round(x*4)/4`).
pub fn snap_minutes(raw: f32) -> i32 {
    (raw / SNAP_MINUTES as f32).round() as i32 * SNAP_MINUTES as i32
}

/// New start for a move that keeps `duration`, clamped to the same day.
pub fn move_start(from_start: u32, duration: u32, delta_min: f32) -> u32 {
    let max = DAY_MINUTES.saturating_sub(duration);
    snap_minutes(from_start as f32 + delta_min).clamp(0, max as i32) as u32
}

/// New start when dragging the top edge: keeps the end, minimum 15 minutes.
pub fn resize_start(from_start: u32, end: u32, delta_min: f32) -> u32 {
    let max = end.saturating_sub(MIN_DURATION);
    snap_minutes(from_start as f32 + delta_min).clamp(0, max as i32) as u32
}

/// New end when dragging the bottom edge: keeps the start, minimum 15 minutes.
pub fn resize_end(start: u32, from_end: u32, delta_min: f32) -> u32 {
    let min = start + MIN_DURATION;
    snap_minutes(from_end as f32 + delta_min).clamp(min as i32, DAY_MINUTES as i32) as u32
}

/// Column under `x`, clamped to the seven visible days.
pub fn column_at(geom: &WeekGeom, x: f32) -> usize {
    (((x - geom.col_x0) / geom.col_w).floor() as i32).clamp(0, 6) as usize
}

/// Height of the top/bottom resize handle band for a block of `height` px.
pub fn handle_band(height: f32) -> f32 {
    (height * 0.22).clamp(2.0, 4.0)
}

/// Resize handle under the pointer, if the block offers one.
pub fn handle_at(b: &WeekBox, pos: (f32, f32)) -> Option<DragKind> {
    if b.all_day || b.readonly || b.end <= b.start || !b.contains(pos.0, pos.1) {
        return None;
    }
    let height = b.rect.bottom - b.rect.top;
    if height < MIN_HANDLE_H {
        return None;
    }
    let band = handle_band(height);
    if pos.1 < b.rect.top + band {
        Some(DragKind::Start)
    } else if pos.1 > b.rect.bottom - band {
        Some(DragKind::End)
    } else {
        None
    }
}

/// Readout next to the pointer ("Wed 11:00 – 11:45").
pub fn readout(day: i32, a: u32, b: u32, all_day: bool) -> String {
    if all_day {
        return format!("{} · All day", short_weekday(day));
    }
    let limit = if a == 0 || b == DAY_MINUTES {
        " · Midnight limit"
    } else {
        ""
    };
    format!(
        "{} {} – {}{}",
        short_weekday(day),
        hm(a),
        hm(b),
        limit
    )
}

/// Quiet line shown in the header after a drop (without the " · Undo" part).
pub fn status_text(kind: DragKind, day: i32, a: u32, b: u32, all_day: bool) -> String {
    if all_day {
        return format!("Moved to {}", short_weekday(day));
    }
    match kind {
        DragKind::Move => format!("Moved to {} {}", short_weekday(day), hm(a)),
        DragKind::Start | DragKind::End => {
            format!("Resized to {} {} – {}", short_weekday(day), hm(a), hm(b))
        }
    }
}

fn rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}

// ---------------------------------------------------------------------------
// Gesture
// ---------------------------------------------------------------------------

impl Drag {
    /// True while a press is armed or a drag is running; main keeps sending
    /// pointer updates and the release until this clears.
    pub fn active(&self) -> bool {
        self.gesture.is_some()
    }

    /// Arm a drag when `pos` is on an editable event or its top/bottom handle.
    /// Returns true when the press is consumed.
    pub fn pointer_down(&mut self, panel: &Panel, pos: (f32, f32)) -> bool {
        if self.gesture.is_some() || panel.week_prompt.is_some() {
            return false;
        }
        let Some(b) = panel
            .week_boxes
            .iter()
            .rev()
            .find(|b| b.contains(pos.0, pos.1))
        else {
            return false;
        };
        if b.readonly || b.rect.bottom - b.rect.top <= 0.0 {
            return false;
        }
        let Some(ev) = panel.events.get(&b.id) else {
            return false;
        };
        if ev.readonly {
            return false;
        }
        let kind = if b.all_day {
            DragKind::Move
        } else {
            handle_at(b, pos).unwrap_or(DragKind::Move)
        };
        self.gesture = Some(Gesture {
            kind,
            id: ev.id.clone(),
            title: ev.title.clone(),
            color: ev.color,
            origin_rect: b.rect,
            origin_day: b.day,
            origin_start: if ev.all_day { 0 } else { ev.start },
            origin_end: if ev.all_day { DAY_MINUTES } else { ev.end },
            all_day: ev.all_day,
            press: pos,
            press_scroll: panel.week_scroll,
            started: false,
            last: pos,
        });
        true
    }

    /// Update the preview for an active drag; true means a redraw is needed.
    pub fn pointer_move(&mut self, panel: &mut Panel, pos: (f32, f32)) -> bool {
        if panel.week_prompt.is_some() {
            return false;
        }
        let Some(g) = self.gesture.as_mut() else {
            panel.week_overlay = None;
            return false;
        };
        g.last = pos;
        if !g.started {
            let dx = pos.0 - g.press.0;
            let dy = pos.1 - g.press.1;
            if dx * dx + dy * dy < DRAG_THRESHOLD * DRAG_THRESHOLD {
                return false;
            }
            g.started = true;
        }
        let overlay = build_overlay(panel, g, pos);
        panel.week_overlay = Some(overlay);
        true
    }

    /// Edge auto-scroll tick while dragging; true means the preview moved.
    pub fn tick(&mut self, panel: &mut Panel) -> bool {
        let Some(g) = self.gesture.as_ref() else {
            return false;
        };
        if !g.started || g.all_day || panel.week_prompt.is_some() {
            return false;
        }
        let top = panel.week_geom.vp_top;
        let y = g.last.1;
        let dy = if y > panel.height - EDGE_BOTTOM {
            EDGE_STEP
        } else if y < top + EDGE_TOP {
            -EDGE_STEP
        } else {
            return false;
        };
        let pos = g.last;
        let before = panel.week_scroll;
        panel.scroll_week(dy);
        if (panel.week_scroll - before).abs() < 0.01 {
            return false;
        }
        self.pointer_move(panel, pos)
    }

    /// Commit the drag through `EventStore`; true means the view changed.
    pub fn pointer_up(&mut self, panel: &mut Panel, pos: (f32, f32)) -> bool {
        if panel.week_prompt.is_some() {
            return false;
        }
        let Some(g) = self.gesture.take() else {
            return false;
        };
        panel.week_overlay = None;
        if !g.started {
            return crate::week_actions::click(panel, pos);
        }
        let mut g2 = g.clone();
        g2.last = pos;
        let ov = build_overlay(panel, &g2, pos);
        let unchanged = ov.dest_day == g.origin_day
            && ov.a == g.origin_start
            && ov.b == g.origin_end;
        if unchanged {
            return true;
        }
        let pending = Pending {
            kind: g.kind,
            id: g.id.clone(),
            day: ov.dest_day,
            a: ov.a,
            b: ov.b,
            all_day: g.all_day,
        };
        if panel
            .events
            .get(&g.id)
            .is_some_and(|e| e.series.is_some())
        {
            panel.week_prompt = Some(Prompt {
                title: "Change recurring event?".to_string(),
                detail: format!("{} · {}", g.title, readout(ov.dest_day, ov.a, ov.b, g.all_day)),
            });
            self.pending = Some(pending);
            return true;
        }
        self.commit(panel, pending, Scope::This);
        true
    }

    /// Answer the recurring prompt: 0 cancel, 1 this event, 2 all events.
    pub fn resolve_prompt(&mut self, panel: &mut Panel, choice: u8) -> bool {
        if panel.week_prompt.take().is_none() {
            return false;
        }
        let Some(p) = self.pending.take() else {
            return true;
        };
        if choice > 0 {
            let scope = if choice >= 2 {
                Scope::Series
            } else {
                Scope::This
            };
            self.commit(panel, p, scope);
        }
        true
    }

    /// Restore the snapshot taken before the last move or resize.
    pub fn undo(&mut self, panel: &mut Panel) -> bool {
        let Some(h) = self.history.take() else {
            return false;
        };
        self.gesture = None;
        self.pending = None;
        panel.events = h.store;
        panel.week_overlay = None;
        panel.week_prompt = None;
        panel.week_status = None;
        true
    }

    /// Escape: drop an active drag or close the recurring prompt. True when
    /// something was cancelled.
    pub fn cancel(&mut self, panel: &mut Panel) -> bool {
        if panel.week_prompt.take().is_some() {
            self.pending = None;
            return true;
        }
        if self.gesture.take().is_some() {
            panel.week_overlay = None;
            return true;
        }
        false
    }

    fn commit(&mut self, panel: &mut Panel, p: Pending, scope: Scope) {
        let snapshot = panel.events.clone();
        let result = if p.all_day {
            panel.events.move_event(&p.id, p.day, 0, scope)
        } else if p.kind == DragKind::Move {
            panel.events.move_event(&p.id, p.day, p.a, scope)
        } else {
            panel.events.resize_event(&p.id, p.a, p.b, scope)
        };
        if result.is_ok() {
            self.history = Some(History { store: snapshot });
            panel.week_status = Some(status_text(
                p.kind, p.day, p.a, p.b, p.all_day,
            ));
        }
    }
}

/// Compute the preview for a started gesture at `pos`.
fn build_overlay(panel: &Panel, g: &Gesture, pos: (f32, f32)) -> Overlay {
    let mut geom = panel.week_geom;
    geom.scroll = panel.week_scroll;
    let scroll_delta = panel.week_scroll - g.press_scroll;
    let dx = pos.0 - g.press.0;
    let dy = pos.1 - g.press.1;
    let delta_min = (dy + scroll_delta) / HOUR_H * 60.0;
    let origin_col = geom.col_of_day(g.origin_day).unwrap_or(0);

    let (dest_col, dest_day, a, b, ghost) = if g.all_day {
        let col = column_at(&geom, pos.0);
        let ghost = rect(
            g.origin_rect.left + dx,
            g.origin_rect.top,
            g.origin_rect.right + dx,
            g.origin_rect.bottom,
        );
        (col, geom.week_start + col as i32, 0, DAY_MINUTES, ghost)
    } else {
        match g.kind {
            DragKind::Move => {
                let col = column_at(&geom, pos.0);
                let dur = g.origin_end.saturating_sub(g.origin_start);
                let a = move_start(g.origin_start, dur, delta_min);
                let b = a + dur;
                let ghost = rect(
                    g.origin_rect.left + dx,
                    g.origin_rect.top + dy,
                    g.origin_rect.right + dx,
                    g.origin_rect.bottom + dy,
                );
                (col, geom.week_start + col as i32, a, b, ghost)
            }
            DragKind::Start => {
                let a = resize_start(g.origin_start, g.origin_end, delta_min);
                (origin_col, g.origin_day, a, g.origin_end, g.origin_rect)
            }
            DragKind::End => {
                let b = resize_end(g.origin_start, g.origin_end, delta_min);
                (origin_col, g.origin_day, g.origin_start, b, g.origin_rect)
            }
        }
    };

    let target = slot_rect(panel, &geom, g, dest_day, dest_col, a, b);
    let ghost = if g.kind == DragKind::Move || g.all_day {
        ghost
    } else {
        // Resizes show the block at the snapped slot.
        rect(
            target.left,
            geom.screen_y(a as f32),
            target.right,
            geom.screen_y(b as f32) - 1.0,
        )
    };
    Overlay {
        kind: g.kind,
        origin_id: g.id.clone(),
        dest_day,
        a,
        b,
        all_day: g.all_day,
        color: g.color,
        title: g.title.clone(),
        ghost,
        target,
        label: readout(dest_day, a, b, g.all_day),
        pointer: pos,
    }
}

/// Dashed drop slot for the dragged event in its destination column, using the
/// same lane placement as the renderer.
fn slot_rect(
    panel: &Panel,
    geom: &WeekGeom,
    g: &Gesture,
    dest_day: i32,
    dest_col: usize,
    a: u32,
    b: u32,
) -> D2D_RECT_F {
    let col_left = geom.col_x(dest_col);
    let col_w = geom.col_w;
    if g.all_day {
        return rect(
            col_left + 2.0,
            g.origin_rect.top,
            col_left + col_w - 1.0,
            g.origin_rect.bottom,
        );
    }
    let mut items: Vec<LaneItem> = panel
        .week_boxes
        .iter()
        .filter(|x| x.day == dest_day && !x.all_day && x.id != g.id && x.end > x.start)
        .map(|x| LaneItem {
            start: x.start as f32,
            end: x.end as f32,
            index: 0,
        })
        .collect();
    let slot = items.len();
    items.push(LaneItem {
        start: a as f32,
        end: b as f32,
        index: slot,
    });
    let place = lanes(&items)
        .into_iter()
        .find(|p| p.index == slot)
        .unwrap_or(crate::ui::week::LanePlace {
            index: slot,
            lane: 0,
            count: 1,
        });
    let left = col_left + col_w * place.lane as f32 / place.count as f32 + 2.0;
    let right = col_left + col_w
        - col_w * (place.count - place.lane - 1) as f32 / place.count as f32
        - 1.0;
    let top = geom.screen_y(a as f32);
    let bottom = top + event_height(b.saturating_sub(a));
    let vp_top = geom.vp_top;
    let vis_top = top.max(vp_top);
    let vis_bottom = bottom.min(panel.height).max(vis_top);
    rect(left, vis_top, right, vis_bottom)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock;
    use crate::ui::week::WEEK_W;

    fn geom() -> WeekGeom {
        WeekGeom {
            week_start: mock::monday(),
            col_x0: 52.0,
            col_w: (WEEK_W - 10.0 - 52.0) / 7.0,
            band_h: 64.0,
            vp_top: 42.0 + 64.0,
            vp_h: 640.0 - 42.0 - 64.0,
            scroll: 344.0,
        }
    }

    fn panel() -> Panel {
        let mut p = Panel::default();
        p.mode = crate::ui::ViewMode::Week;
        p.limit = Some(640.0);
        p.mock = true;
        p.events = mock::store();
        p.week_scroll = 344.0;
        p.week_geom = geom();
        p.height = 640.0;
        p.today = mock::today();
        p.now = mock::now_minutes();
        p.day = mock::today();
        let g = p.week_geom;
        for i in 0..7i32 {
            let day = g.week_start + i;
            let x = g.col_x(i as usize);
            for e in p.events.on(day) {
                let r = if e.all_day {
                    rect(x + 2.0, 42.0 + 35.0, x + g.col_w - 1.0, 42.0 + 35.0 + 21.0)
                } else {
                    let top = g.screen_y(e.start as f32);
                    rect(
                        x + 2.0,
                        top,
                        x + g.col_w - 1.0,
                        top + event_height(e.end - e.start),
                    )
                };
                p.week_boxes.push(WeekBox {
                    rect: r,
                    id: e.id.clone(),
                    day: e.day,
                    all_day: e.all_day,
                    readonly: e.readonly,
                    start: e.start,
                    end: e.end,
                });
            }
        }
        p
    }

    fn box_of(p: &Panel, id: &str) -> WeekBox {
        p.week_boxes.iter().find(|b| b.id == id).unwrap().clone()
    }

    fn center(r: &D2D_RECT_F) -> (f32, f32) {
        ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
    }

    #[test]
    fn snap_rounds_to_quarter_hours() {
        assert_eq!(snap_minutes(0.0), 0);
        assert_eq!(snap_minutes(7.0), 0);
        assert_eq!(snap_minutes(8.0), 15);
        assert_eq!(snap_minutes(52.0), 45);
        assert_eq!(snap_minutes(53.0), 60);
        assert_eq!(snap_minutes(-7.0), 0);
        assert_eq!(snap_minutes(-8.0), -15);
    }

    #[test]
    fn move_keeps_duration_and_stops_at_midnight() {
        assert_eq!(move_start(960, 45, 60.0), 1020);
        assert_eq!(move_start(960, 45, -30.0), 930);
        // Snap to 15 minutes.
        assert_eq!(move_start(960, 45, 9.0), 975);
        assert_eq!(move_start(960, 45, 4.0), 960);
        // Clamped at both edges of the day, duration preserved.
        assert_eq!(move_start(960, 45, 1000.0), 1395);
        assert_eq!(move_start(960, 45, -2000.0), 0);
        assert_eq!(move_start(0, 1440, 60.0), 0);
        assert_eq!(move_start(60, 90, 2000.0), 1350);
    }

    #[test]
    fn resize_respects_minimum_fifteen_minutes() {
        let s = resize_start(900, 960, 100.0);
        assert_eq!(s, 945);
        assert_eq!(960 - s, 15);
        let s = resize_start(900, 960, -500.0);
        assert_eq!(s, 405);
        assert_eq!(resize_start(900, 960, -2000.0), 0);
        let e = resize_end(900, 960, -300.0);
        assert_eq!(e, 915);
        assert_eq!(e - 900, 15);
        assert_eq!(resize_end(900, 960, 500.0), 1440);
        assert_eq!(resize_start(900, 915, 60.0), 900);
        assert_eq!(resize_end(900, 915, -60.0), 915);
        // Quarter-hour grid.
        assert_eq!(resize_end(840, 930, 13.0), 945);
        assert_eq!(resize_start(660, 720, -13.0), 645);
    }

    #[test]
    fn columns_clamp_to_the_visible_week() {
        let g = geom();
        assert_eq!(column_at(&g, 0.0), 0);
        assert_eq!(column_at(&g, 51.9), 0);
        assert_eq!(column_at(&g, 52.0), 0);
        assert_eq!(column_at(&g, 52.0 + 3.5 * g.col_w), 3);
        assert_eq!(column_at(&g, 10_000.0), 6);
    }

    #[test]
    fn readout_and_status_match_the_prototype() {
        let wed = mock::monday() + 2;
        let thu = mock::monday() + 3;
        assert_eq!(readout(wed, 660, 705, false), "Wed 11:00 – 11:45");
        assert_eq!(
            readout(thu, 1080, 1440, false),
            "Thu 18:00 – 24:00 · Midnight limit"
        );
        assert_eq!(
            readout(thu, 0, 60, false),
            "Thu 0:00 – 1:00 · Midnight limit"
        );
        assert_eq!(readout(thu, 0, 1440, true), "Thu · All day");
        assert_eq!(status_text(DragKind::Move, thu, 660, 705, false), "Moved to Thu 11:00");
        assert_eq!(
            status_text(DragKind::End, wed, 840, 975, false),
            "Resized to Wed 14:00 – 16:15"
        );
        assert_eq!(status_text(DragKind::Move, thu, 0, 1440, true), "Moved to Thu");
    }

    #[test]
    fn handles_only_where_the_title_is_not_covered() {
        let r = rect(100.0, 200.0, 200.0, 242.0);
        let mk = |all_day, readonly, r: D2D_RECT_F| WeekBox {
            rect: r,
            id: "x".into(),
            day: 1,
            all_day,
            readonly,
            start: 600,
            end: 660,
        };
        let b = mk(false, false, r);
        let band = handle_band(42.0);
        assert!(band <= 4.0);
        assert_eq!(handle_at(&b, (150.0, 200.0 + band - 0.5)), Some(DragKind::Start));
        assert_eq!(handle_at(&b, (150.0, 242.0 - band + 0.5)), Some(DragKind::End));
        assert_eq!(handle_at(&b, (150.0, 221.0)), None);
        // The title band (between the handles) stays free for the move gesture.
        assert_eq!(handle_at(&b, (150.0, 200.0 + band + 0.5)), None);
        assert_eq!(handle_at(&mk(true, false, r), (150.0, 201.0)), None);
        assert_eq!(handle_at(&mk(false, true, r), (150.0, 201.0)), None);
        // A 15-minute block keeps its whole surface for the title.
        let short = rect(100.0, 200.0, 200.0, 210.0);
        assert_eq!(handle_at(&mk(false, false, short), (150.0, 200.5)), None);
    }

    #[test]
    fn drag_moves_an_event_across_days() {
        let mut p = panel();
        let mut d = Drag::default();
        let id = "mock-product-sync"; // Tue 16:00 – 16:45
        let b = box_of(&p, id);
        let (px, py) = center(&b.rect);
        assert!(d.pointer_down(&p, (px, py)));
        assert!(d.active());
        // Move to Wednesday 11:00: column 2, pointer up by 5 hours.
        let g = p.week_geom;
        let target_y = py - 5.0 * HOUR_H;
        let target_x = g.col_x(2) + 40.0;
        assert!(d.pointer_move(&mut p, (target_x, target_y)));
        let ov = p.week_overlay.as_ref().unwrap().clone();
        assert_eq!(ov.dest_day, mock::monday() + 2);
        assert_eq!((ov.a, ov.b), (660, 705));
        assert_eq!(ov.label, "Wed 11:00 – 11:45");
        // Ghost follows the pointer 1:1.
        assert!((ov.ghost.left - (b.rect.left + target_x - px)).abs() < 0.01);
        assert!((ov.ghost.top - (b.rect.top + target_y - py)).abs() < 0.01);
        // Readout snapped slot is a different position than the raw ghost.
        assert!(d.pointer_up(&mut p, (target_x, target_y)));
        assert!(p.week_overlay.is_none());
        let e = p.events.get(id).unwrap();
        assert_eq!((e.day, e.start, e.end), (mock::monday() + 2, 660, 705));
        assert_eq!(p.week_status.as_deref(), Some("Moved to Wed 11:00"));
        assert!(d.undo(&mut p));
        let e = p.events.get(id).unwrap();
        assert_eq!((e.day, e.start, e.end), (mock::today(), 960, 1005));
        assert!(p.week_status.is_none());
    }

    #[test]
    fn press_under_threshold_is_a_click_not_a_move() {
        let mut p = panel();
        let mut d = Drag::default();
        let b = box_of(&p, "mock-product-sync");
        let (px, py) = center(&b.rect);
        assert!(d.pointer_down(&p, (px, py)));
        assert!(!d.pointer_move(&mut p, (px + 1.0, py + 1.0)));
        assert!(p.week_overlay.is_none());
        assert!(!d.pointer_up(&mut p, (px + 1.0, py + 1.0)));
        assert!(p.week_status.is_none());
        assert_eq!(p.events.get("mock-product-sync").unwrap().start, 960);
    }

    #[test]
    fn resize_bottom_edge_snaps_and_commits() {
        let mut p = panel();
        let mut d = Drag::default();
        let id = "mock-accessibility"; // Tue 14:00 – 15:30
        let b = box_of(&p, id);
        let x = (b.rect.left + b.rect.right) / 2.0;
        let edge_y = b.rect.bottom - 1.0;
        assert!(d.pointer_down(&p, (x, edge_y)));
        // Drag the end down by 45 minutes (43 px per hour).
        let dy = 45.0 / 60.0 * HOUR_H;
        assert!(d.pointer_move(&mut p, (x, edge_y + dy)));
        let ov = p.week_overlay.as_ref().unwrap().clone();
        assert_eq!(ov.kind, DragKind::End);
        assert_eq!((ov.a, ov.b), (840, 975));
        assert_eq!(ov.label, "Tue 14:00 – 16:15");
        assert!(d.pointer_up(&mut p, (x, edge_y + dy)));
        let e = p.events.get(id).unwrap();
        assert_eq!((e.start, e.end), (840, 975));
        assert_eq!(p.week_status.as_deref(), Some("Resized to Tue 14:00 – 16:15"));
        assert!(d.undo(&mut p));
        assert_eq!(p.events.get(id).unwrap().end, 930);
    }

    #[test]
    fn resize_top_edge_and_minimum_duration() {
        let mut p = panel();
        let mut d = Drag::default();
        let id = "mock-product-sync"; // 16:00 – 16:45
        let b = box_of(&p, id);
        let x = (b.rect.left + b.rect.right) / 2.0;
        let top_y = b.rect.top + 1.0;
        assert!(d.pointer_down(&p, (x, top_y)));
        // Drag far down: start clamps at end - 15 minutes.
        let far = top_y + 400.0;
        assert!(d.pointer_move(&mut p, (x, far)));
        let ov = p.week_overlay.as_ref().unwrap().clone();
        assert_eq!(ov.kind, DragKind::Start);
        assert_eq!((ov.a, ov.b), (990, 1005));
        assert!(d.pointer_up(&mut p, (x, far)));
        let e = p.events.get(id).unwrap();
        assert_eq!((e.start, e.end), (990, 1005));
    }

    #[test]
    fn readonly_and_all_day_rules() {
        let mut p = panel();
        let mut d = Drag::default();
        // Read-only events never arm a drag.
        let ro = box_of(&p, "mock-research");
        let (rx, ry) = center(&ro.rect);
        assert!(!d.pointer_down(&p, (rx, ry)));
        // All-day events move between days only.
        let ad = box_of(&p, "mock-marta"); // Tue all day
        let (ax, ay) = center(&ad.rect);
        assert!(d.pointer_down(&p, (ax, ay)));
        let g = p.week_geom;
        // Vertical movement must not change the time.
        let tx = g.col_x(3) + 30.0;
        assert!(d.pointer_move(&mut p, (tx, ay + 200.0)));
        let ov = p.week_overlay.as_ref().unwrap().clone();
        assert_eq!(ov.dest_day, mock::monday() + 3);
        assert_eq!((ov.a, ov.b), (0, DAY_MINUTES));
        assert_eq!(ov.label, "Thu · All day");
        assert!((ov.target.top - ad.rect.top).abs() < 0.01);
        assert!(d.pointer_up(&mut p, (tx, ay + 200.0)));
        let e = p.events.get("mock-marta").unwrap();
        assert_eq!((e.day, e.all_day, e.start, e.end), (mock::monday() + 3, true, 0, 1440));
        assert_eq!(p.week_status.as_deref(), Some("Moved to Thu"));
        assert!(d.undo(&mut p));
        assert_eq!(p.events.get("mock-marta").unwrap().day, mock::today());
    }

    #[test]
    fn recurring_drag_asks_and_resolves_scope() {
        let mut p = panel();
        let mut d = Drag::default();
        let id = "mock-standup-w1-tue"; // Tue 8:30 – 9:00, series team-standup
        let b = box_of(&p, id);
        let (px, py) = center(&b.rect);
        assert!(d.pointer_down(&p, (px, py)));
        let g = p.week_geom;
        let tx = g.col_x(2) + 40.0;
        let ty = py + 60.0;
        assert!(d.pointer_move(&mut p, (tx, ty)));
        assert!(d.pointer_up(&mut p, (tx, ty)));
        // Not committed yet: the prompt is open.
        let prompt = p.week_prompt.clone().unwrap();
        assert_eq!(prompt.title, "Change recurring event?");
        assert!(prompt.detail.starts_with("Team stand-up · Wed "));
        assert_eq!(p.events.get(id).unwrap().day, mock::today());
        // Cancel keeps the store unchanged.
        assert!(d.cancel(&mut p));
        assert!(p.week_prompt.is_none());
        assert_eq!(p.events.get(id).unwrap().day, mock::today());
        // Again, this time "All events".
        assert!(d.pointer_down(&p, (px, py)));
        assert!(d.pointer_move(&mut p, (tx, ty)));
        assert!(d.pointer_up(&mut p, (tx, ty)));
        assert!(d.resolve_prompt(&mut p, 2));
        let moved_day = p.events.get(id).unwrap().day;
        assert_eq!(moved_day, mock::monday() + 2);
        // Every occurrence shifted by the same day delta and start time.
        let delta = moved_day - mock::today();
        assert_eq!(delta, 1);
        let start = p.events.get(id).unwrap().start;
        for (other, offset) in [("mock-standup-w2", 8), ("mock-standup-w3", 15)] {
            let e = p.events.get(other).unwrap();
            assert_eq!((e.day, e.start), (mock::monday() + offset + delta, start));
        }
        assert!(p.week_status.as_deref().unwrap().starts_with("Moved to Wed "));
        assert!(d.undo(&mut p));
        assert_eq!(p.events.get(id).unwrap().day, mock::today());
        assert_eq!(p.events.get("mock-standup-w2").unwrap().day, mock::monday() + 8);
    }

    #[test]
    fn scope_this_changes_one_occurrence() {
        let mut p = panel();
        let mut d = Drag::default();
        let id = "mock-standup-w1-tue";
        let b = box_of(&p, id);
        let (px, py) = center(&b.rect);
        assert!(d.pointer_down(&p, (px, py)));
        let g = p.week_geom;
        let tx = g.col_x(2) + 40.0;
        let ty = py + 60.0;
        assert!(d.pointer_move(&mut p, (tx, ty)));
        assert!(d.pointer_up(&mut p, (tx, ty)));
        assert!(d.resolve_prompt(&mut p, 1));
        assert_eq!(p.events.get(id).unwrap().day, mock::monday() + 2);
        assert_eq!(p.events.get("mock-standup-w2").unwrap().day, mock::monday() + 8);
        assert_eq!(p.events.get("mock-standup-w2").unwrap().start, 510);
    }

    #[test]
    fn cancelled_drag_leaves_the_store_untouched() {
        let mut p = panel();
        let mut d = Drag::default();
        let id = "mock-product-sync";
        let b = box_of(&p, id);
        let (px, py) = center(&b.rect);
        assert!(d.pointer_down(&p, (px, py)));
        let g = p.week_geom;
        assert!(d.pointer_move(&mut p, (g.col_x(2) + 40.0, py - 120.0)));
        assert!(p.week_overlay.is_some());
        assert!(d.cancel(&mut p));
        assert!(p.week_overlay.is_none());
        assert!(!d.active());
        assert!(!d.pointer_up(&mut p, (g.col_x(2) + 40.0, py - 120.0)));
        let e = p.events.get(id).unwrap();
        assert_eq!((e.day, e.start, e.end), (mock::today(), 960, 1005));
        assert!(p.week_status.is_none());
        // cancel again is a no-op (Escape falls through to the panel)
        assert!(!d.cancel(&mut p));
    }

    #[test]
    fn edge_scroll_moves_the_preview_while_dragging() {
        let mut p = panel();
        let mut d = Drag::default();
        let id = "mock-family"; // Sun 12:00 – 13:30
        let b = box_of(&p, id);
        let (px, py) = center(&b.rect);
        assert!(d.pointer_down(&p, (px, py)));
        assert!(d.pointer_move(&mut p, (px, 630.0)));
        let before_scroll = p.week_scroll;
        let before = p.week_overlay.as_ref().unwrap().a;
        assert!(d.tick(&mut p));
        assert!(p.week_scroll > before_scroll);
        // Scrolling moves later times under a still pointer, so the snapped
        // slot advances a quarter hour (8 px of scroll is ~11 minutes).
        let after = p.week_overlay.as_ref().unwrap().a;
        assert_eq!(after - before, 15);
        assert!(d.cancel(&mut p));
    }

    #[test]
    fn stale_or_missing_events_never_arm() {
        let mut p = panel();
        let mut d = Drag::default();
        // Real-mode boxes (ids not in the store) do not drag.
        p.week_boxes.push(WeekBox {
            rect: rect(100.0, 300.0, 200.0, 340.0),
            id: "google-id".into(),
            day: mock::today(),
            all_day: false,
            readonly: false,
            start: 600,
            end: 660,
        });
        assert!(!d.pointer_down(&p, (150.0, 320.0)));
        assert!(!d.pointer_move(&mut p, (150.0, 320.0)));
        assert!(!d.pointer_up(&mut p, (150.0, 320.0)));
        // Nothing under the pointer.
        assert!(!d.pointer_down(&p, (5.0, 5.0)));
        // A drag already armed ignores a second press.
        let b = box_of(&p, "mock-product-sync");
        let (px, py) = center(&b.rect);
        assert!(d.pointer_down(&p, (px, py)));
        assert!(!d.pointer_down(&p, (px, py)));
    }
}
