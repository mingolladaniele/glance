//! Week view geometry and rendering, following the C1 prototype.
//!
//! This module is a child of `ui` (declared with `#[path = "week.rs"]` in
//! `ui.rs`) so the renderer can use `Panel`'s private draw helpers. Phase 2
//! modules use the public geometry helpers, `WeekBox` hit data and the event
//! store API instead of touching drawing code.

#![allow(dead_code)]

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use super::{rect, rgb, white, Color, Font, Gfx, Hit, Panel, Prim, HOVER, NOW};
use crate::data::civil_from_days;
use crate::events::CalEvent;
use crate::week_drag::{self, DragKind};

pub const WEEK_W: f32 = 840.0;
pub const RIGHT_MARGIN: f32 = 10.0;
pub const AXIS_W: f32 = 52.0;
pub const HOUR_H: f32 = 43.0;
pub const GRID_TOP: f32 = 8.0;
pub const CONTENT_H: f32 = 1048.0;
pub const DEFAULT_SCROLL: f32 = 344.0;
pub const DAY_HEAD_H: f32 = 34.0;
pub const BAND_H: f32 = 64.0;
pub const ALLDAY_TOP: f32 = 35.0;
pub const ALLDAY_H: f32 = 21.0;
pub const ALLDAY_STEP: f32 = 23.0;
/// Extra all-day rows shown before the band stops growing (prototype cap).
pub const MAX_EXTRA_ALL_DAY: usize = 3;

const GRID_LINE: Color = white(22.0 / 255.0);
const COL_LINE: Color = white(15.0 / 255.0);
const AXIS_TEXT: Color = white(168.0 / 255.0);
const WEEKDAY_TEXT: Color = white(187.0 / 255.0);
const CURRENT_TEXT: u32 = 0xff9b94;
const EVENT_TIME: Color = white(202.0 / 255.0);
const EVENT_BASE: [f32; 3] = [34.0 / 255.0, 34.0 / 255.0, 37.0 / 255.0];
const WEEKDAYS_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Pointer cursor requested by the week view (resize edges, drag body).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Cursor {
    #[default]
    Arrow,
    Move,
    Resize,
}

/// Pure geometry of a rendered week. Stored on the panel so phase 2 modules can
/// map pointer positions to days and minutes without re-deriving layout.
#[derive(Clone, Copy, Debug)]
pub struct WeekGeom {
    pub week_start: i32,
    pub col_x0: f32,
    pub col_w: f32,
    pub band_h: f32,
    pub vp_top: f32,
    pub vp_h: f32,
    pub scroll: f32,
}

impl Default for WeekGeom {
    fn default() -> Self {
        Self {
            week_start: 0,
            col_x0: AXIS_W,
            col_w: (WEEK_W - RIGHT_MARGIN - AXIS_W) / 7.0,
            band_h: BAND_H,
            vp_top: super::HEAD_H + BAND_H,
            vp_h: 640.0 - super::HEAD_H - BAND_H,
            scroll: DEFAULT_SCROLL,
        }
    }
}

impl WeekGeom {
    pub fn col_x(&self, i: usize) -> f32 {
        self.col_x0 + i as f32 * self.col_w
    }

    pub fn col_of_day(&self, day: i32) -> Option<usize> {
        let i = day - self.week_start;
        (0..7).contains(&i).then_some(i as usize)
    }

    pub fn day_at(&self, x: f32) -> Option<i32> {
        if x < self.col_x0 {
            return None;
        }
        let i = ((x - self.col_x0) / self.col_w).floor() as i32;
        (0..7).contains(&i).then(|| self.week_start + i)
    }

    /// Minutes from midnight at a panel-space y coordinate.
    pub fn minutes_at(&self, y: f32) -> f32 {
        (y - self.vp_top + self.scroll - GRID_TOP) / HOUR_H * 60.0
    }

    /// Panel-space y coordinate of a time of day.
    pub fn screen_y(&self, minutes: f32) -> f32 {
        self.vp_top + GRID_TOP + minutes / 60.0 * HOUR_H - self.scroll
    }

    /// Content-space y coordinate relative to the viewport top (unscrolled).
    pub fn content_y(&self, minutes: f32) -> f32 {
        GRID_TOP + minutes / 60.0 * HOUR_H
    }
}

/// Interactive rectangle of an event in week mode, in panel coordinates.
#[derive(Clone, Debug)]
pub struct WeekBox {
    pub rect: D2D_RECT_F,
    pub id: String,
    pub day: i32,
    pub all_day: bool,
    pub readonly: bool,
    pub start: u32,
    pub end: u32,
}

impl WeekBox {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.rect.left && x < self.rect.right && y >= self.rect.top && y < self.rect.bottom
    }
}

/// Lane placement for overlapping timed events (same algorithm as the prototype).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaneItem {
    pub start: f32,
    pub end: f32,
    pub index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LanePlace {
    pub index: usize,
    pub lane: usize,
    pub count: usize,
}

pub fn lanes(items: &[LaneItem]) -> Vec<LanePlace> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| {
        items[a]
            .start
            .total_cmp(&items[b].start)
            .then(a.cmp(&b))
    });
    let mut out: Vec<LanePlace> = Vec::new();
    let mut active: Vec<(f32, usize)> = Vec::new();
    let mut group: Vec<usize> = Vec::new();
    let mut max = 0usize;
    for &i in &order {
        let item = items[i];
        active.retain(|&(end, _)| end > item.start);
        if active.is_empty() && !group.is_empty() {
            for &p in &group {
                out[p].count = max;
            }
            group.clear();
            max = 0;
        }
        let mut lane = 0usize;
        while active.iter().any(|&(_, l)| l == lane) {
            lane += 1;
        }
        max = max.max(lane + 1);
        active.push((item.end, lane));
        out.push(LanePlace {
            index: i,
            lane,
            count: 0,
        });
        group.push(out.len() - 1);
    }
    for &p in &group {
        out[p].count = max;
    }
    out
}

/// Monday-based weekday index (Mon = 0 .. Sun = 6).
pub fn weekday_index(day: i32) -> i32 {
    (day + 3).rem_euclid(7)
}

pub fn monday_of(day: i32) -> i32 {
    day - weekday_index(day)
}

pub fn short_weekday(day: i32) -> &'static str {
    // data::weekday is Sunday-based; reuse its index math through civil date.
    let idx = (day + 4).rem_euclid(7) as usize;
    WEEKDAYS_SHORT[idx]
}

pub fn date_short(day: i32) -> String {
    let (_, m, d) = civil_from_days(day);
    format!("{} {d}", MONTHS_SHORT[(m - 1).clamp(0, 11) as usize])
}

pub fn month_short(day: i32) -> &'static str {
    let (_, m, _) = civil_from_days(day);
    MONTHS_SHORT[(m - 1).clamp(0, 11) as usize]
}

pub fn day_of_month(day: i32) -> u32 {
    civil_from_days(day).2
}

pub fn short_day_title(day: i32) -> String {
    format!("{}, {}", short_weekday(day), date_short(day))
}

pub fn week_title(day: i32) -> String {
    let a = monday_of(day);
    let b = a + 6;
    if month_short(a) == month_short(b) {
        format!("{} – {}", date_short(a), day_of_month(b))
    } else {
        format!("{} – {}", date_short(a), date_short(b))
    }
}

pub fn all_day_band_h(max_rows: usize) -> f32 {
    BAND_H + max_rows.saturating_sub(1).min(MAX_EXTRA_ALL_DAY) as f32 * ALLDAY_STEP
}

pub fn event_height(duration_minutes: u32) -> f32 {
    if duration_minutes == 0 {
        ALLDAY_H
    } else {
        (duration_minutes as f32 * HOUR_H / 60.0 - 1.0).max(10.0)
    }
}

pub fn event_top(start_minutes: u32) -> f32 {
    GRID_TOP + start_minutes as f32 / 60.0 * HOUR_H
}

fn scale_color(hex: u32, factor: f32) -> [f32; 3] {
    [
        (((hex >> 16) & 0xff) as f32 / 255.0 * factor).min(1.0),
        (((hex >> 8) & 0xff) as f32 / 255.0 * factor).min(1.0),
        ((hex & 0xff) as f32 / 255.0 * factor).min(1.0),
    ]
}

/// `color-mix(in srgb, <event> 31%, #222225)` with optional brightness boost.
pub fn mix_color(hex: u32, alpha: f32, boost: f32) -> Color {
    let c = scale_color(hex, boost);
    let b = [
        (EVENT_BASE[0] * boost).min(1.0),
        (EVENT_BASE[1] * boost).min(1.0),
        (EVENT_BASE[2] * boost).min(1.0),
    ];
    let t = 0.31;
    [
        t * c[0] + (1.0 - t) * b[0],
        t * c[1] + (1.0 - t) * b[1],
        t * c[2] + (1.0 - t) * b[2],
        alpha,
    ]
}

pub fn bar_color(hex: u32, alpha: f32, boost: f32) -> Color {
    let c = scale_color(hex, boost);
    [c[0], c[1], c[2], alpha]
}

pub fn fits(gfx: &Gfx, font: Font, text: &str, width: f32, lines: usize, line_h: f32) -> bool {
    gfx.para_height(font, text, width) <= lines as f32 * line_h + 0.5
}

/// Longest prefix of `text` plus an ellipsis that fits in `lines` lines.
pub fn fit_wrapped(
    gfx: &Gfx,
    font: Font,
    text: &str,
    width: f32,
    lines: usize,
    line_h: f32,
) -> String {
    if fits(gfx, font, text, width, lines, line_h) {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate: String = chars[..mid].iter().collect::<String>().trim_end().to_string() + "…";
        if fits(gfx, font, &candidate, width, lines, line_h) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut out: String = chars[..lo].iter().collect::<String>().trim_end().to_string();
    out.push('…');
    out
}

fn current_tint() -> Color {
    rgb(NOW, 9.0 / 255.0)
}

impl Panel {
    /// Events for one day coming from the active source (mock store or Google store).
    pub(super) fn week_day_events(&self, day: i32) -> Vec<CalEvent> {
        if self.mock {
            self.events.on(day).into_iter().cloned().collect()
        } else {
            crate::events::from_data_days(&self.store.days, day)
        }
    }

    pub(super) fn build_week(&mut self, gfx: &Gfx) {
        self.height = self.max_h().ceil();
        let week_start = monday_of(self.day);
        let columns: Vec<Vec<CalEvent>> = (0..7i32)
            .map(|i| self.week_day_events(week_start + i))
            .collect();
        let max_all_day = columns
            .iter()
            .map(|list| list.iter().filter(|e| e.all_day).count())
            .max()
            .unwrap_or(0);
        let band_h = all_day_band_h(max_all_day);
        let vp_top = super::HEAD_H + band_h;
        let vp_h = (self.height - vp_top).max(0.0);
        let scroll_max = (CONTENT_H - vp_h).max(0.0);
        self.week_scroll = self.week_scroll.clamp(0.0, scroll_max);
        let col_w = (self.width() - RIGHT_MARGIN - AXIS_W) / 7.0;
        let geom = WeekGeom {
            week_start,
            col_x0: AXIS_W,
            col_w,
            band_h,
            vp_top,
            vp_h,
            scroll: self.week_scroll,
        };
        self.week_geom = geom;
        let overlay = self.week_overlay.clone();
        self.prims.clear();
        self.hits.clear();
        self.week_boxes.clear();
        self.in_content = false;
        self.header(gfx);

        // Band: today tint, weekday buttons, all-day events.
        self.in_content = true;
        for i in 0..7 {
            let day = week_start + i as i32;
            let x = geom.col_x(i);
            if day == self.today {
                self.prims.push(Prim::Fill(
                    rect(x, super::HEAD_H, x + col_w, super::HEAD_H + band_h),
                    0.0,
                    current_tint(),
                ));
            }
        }
        // "All day" axis label, vertically at band top + 38 (prototype).
        self.text_right(
            rect(0.0, super::HEAD_H + 38.0 - 1.0, AXIS_W - 9.0, super::HEAD_H + 38.0 + 15.0),
            "All day",
            Font::Tiny,
            AXIS_TEXT,
        );
        for i in 0..7 {
            let day = week_start + i as i32;
            let x = geom.col_x(i);
            let r = rect(x, super::HEAD_H, x + col_w, super::HEAD_H + DAY_HEAD_H);
            let on = self.hov(&r);
            if on {
                self.prims.push(Prim::Fill(r, 4.0, HOVER));
            }
            let current = day == self.today;
            let label = format!("{} {}", short_weekday(day), day_of_month(day));
            let font = if current {
                Font::WeekdayBold
            } else {
                Font::Sub
            };
            let color = if current {
                rgb(CURRENT_TEXT, 1.0)
            } else {
                WEEKDAY_TEXT
            };
            let lw = gfx.measure(font, &label);
            let cx = x + col_w / 2.0;
            self.text(
                rect(cx - lw / 2.0 - 1.0, r.top, cx + lw / 2.0 + 2.0, r.bottom),
                label,
                font,
                color,
            );
            self.hit(r, Hit::WeekDay(day));
        }
        for (i, list) in columns.iter().enumerate() {
            let day = week_start + i as i32;
            let x = geom.col_x(i);
            let all_day: Vec<CalEvent> = list.iter().filter(|e| e.all_day).cloned().collect();
            for (k, e) in all_day.iter().take(MAX_EXTRA_ALL_DAY + 1).enumerate() {
                let top = super::HEAD_H + ALLDAY_TOP + k as f32 * ALLDAY_STEP;
                let r = rect(x + 2.0, top, x + col_w - 1.0, top + ALLDAY_H);
                if overlay.as_ref().is_some_and(|ov| ov.origin_id == e.id) {
                    self.prims
                        .push(Prim::Fill(r, 4.0, mix_color(e.color, 0.12, 1.0)));
                    continue;
                }
                let rect_box = self.draw_week_block(gfx, e, day, r, 1, false);
                self.week_boxes.push(WeekBox {
                    rect: rect_box,
                    id: e.id.clone(),
                    day,
                    all_day: true,
                    readonly: e.readonly,
                    start: 0,
                    end: 1440,
                });
            }
        }

        // Scrollable timed grid.
        self.prims.push(Prim::PushClip(rect(0.0, vp_top, self.width(), self.height)));
        for i in 0..7 {
            let day = week_start + i as i32;
            let x = geom.col_x(i);
            if day == self.today {
                self.prims.push(Prim::Fill(
                    rect(
                        x,
                        vp_top,
                        x + col_w,
                        (vp_top + CONTENT_H - self.week_scroll).min(self.height),
                    ),
                    0.0,
                    current_tint(),
                ));
            }
            // Column background lines (CSS .lines top 8 bottom 8).
            let line_top = vp_top + GRID_TOP - self.week_scroll;
            let line_bottom = vp_top + GRID_TOP + 24.0 * HOUR_H - self.week_scroll;
            self.prims.push(Prim::Fill(
                rect(x, line_top, x + 1.0, line_bottom + 1.0),
                0.0,
                COL_LINE,
            ));
            for h in 0..=24 {
                let y = vp_top + GRID_TOP + h as f32 * HOUR_H - self.week_scroll;
                self.prims.push(Prim::Fill(
                    rect(x, y, x + col_w, y + 1.0),
                    0.0,
                    GRID_LINE,
                ));
            }
        }
        // Hour labels.
        for h in 0..=24u32 {
            let cy = vp_top + 1.0 + h as f32 * HOUR_H - self.week_scroll;
            self.text_right(
                rect(0.0, cy - 1.0, AXIS_W - 9.0, cy + 15.0),
                format!("{h}:00"),
                Font::Tiny,
                AXIS_TEXT,
            );
        }
        // Timed events, side by side when overlapping.
        let mut timed_boxes: Vec<WeekBox> = Vec::new();
        for (i, list) in columns.iter().enumerate() {
            let day = week_start + i as i32;
            let x = geom.col_x(i);
            let mut timed: Vec<CalEvent> = list.iter().filter(|e| e.timed()).cloned().collect();
            // While a drag is running the destination column reflows around the
            // snapped slot and the source block is hidden (same day) or dimmed.
            let drop_here = overlay
                .as_ref()
                .is_some_and(|ov| !ov.all_day && ov.dest_day == day);
            if let Some(ov) = overlay.as_ref().filter(|_| drop_here) {
                timed.retain(|e| e.id != ov.origin_id);
            }
            let mut items: Vec<LaneItem> = timed
                .iter()
                .map(|e| LaneItem {
                    start: e.start as f32,
                    end: e.end as f32,
                    index: 0,
                })
                .collect();
            if let Some(ov) = overlay.as_ref().filter(|_| drop_here) {
                items.push(LaneItem {
                    start: ov.a as f32,
                    end: ov.b as f32,
                    index: timed.len(),
                });
            }
            let places = lanes(&items);
            for p in places {
                if p.index >= timed.len() {
                    continue;
                }
                let e = &timed[p.index];
                let h = event_height(e.end - e.start);
                let top = vp_top + event_top(e.start) - self.week_scroll;
                let left = x + col_w * p.lane as f32 / p.count as f32 + 2.0;
                let right =
                    x + col_w - col_w * (p.count - p.lane - 1) as f32 / p.count as f32 - 1.0;
                let r = rect(left, top, right, top + h);
                if overlay.as_ref().is_some_and(|ov| ov.origin_id == e.id) {
                    self.prims
                        .push(Prim::Fill(r, 4.0, mix_color(e.color, 0.12, 1.0)));
                    continue;
                }
                let rect_box = self.draw_week_block(gfx, e, day, r, p.count, true);
                timed_boxes.push(WeekBox {
                    rect: rect_box,
                    id: e.id.clone(),
                    day,
                    all_day: false,
                    readonly: e.readonly,
                    start: e.start,
                    end: e.end,
                });
            }
        }
        // Now marker in today's column.
        if let Some(i) = geom.col_of_day(self.today) {
            let x = geom.col_x(i);
            let y = geom.screen_y(self.now as f32) + 0.5;
            if y >= vp_top && y <= self.height {
                self.prims
                    .push(Prim::Fill(rect(x, y - 0.5, x + col_w, y + 0.5), 0.0, rgb(NOW, 1.0)));
                self.prims
                    .push(Prim::Circle(x, y, 3.5, Some(rgb(NOW, 1.0)), None));
            }
        }
        self.prims.push(Prim::PopClip);
        self.week_boxes.extend(timed_boxes);
        self.content_h = 0.0;
        self.in_content = false;
        self.week_cursor = self.cursor_for(overlay.as_ref());
        if let Some(ov) = overlay.as_ref() {
            self.draw_week_overlay(gfx, ov);
        }
        crate::week_actions::draw(self, gfx);
        if let Some(prompt) = self.week_ui.prompt.clone() {
            self.draw_week_prompt(gfx, &prompt);
        }
    }

    /// Draw one event block (all-day or timed) and return its interactive rect.
    fn draw_week_block(
        &mut self,
        gfx: &Gfx,
        e: &CalEvent,
        day: i32,
        r: D2D_RECT_F,
        count: usize,
        timed: bool,
    ) -> D2D_RECT_F {
        let ended = day < self.today
            || (day == self.today && !e.all_day && e.end <= self.now);
        let hover = self
            .mouse
            .is_some_and(|(mx, my)| mx >= r.left && mx < r.right && my >= r.top && my < r.bottom);
        let alpha = if ended && !hover { 0.62 } else { 1.0 };
        let boost = if hover { 1.24 } else { 1.0 };
        let height = r.bottom - r.top;
        let dur = e.end.saturating_sub(e.start);
        let short = timed && dur <= 15;
        let split = count > 1;
        let title_font = if split {
            Font::Tiny
        } else {
            Font::EventTitle
        };
        let pad_top = if split { 1.0 } else { 2.0 };
        self.prims.push(Prim::PushClip(r));
        self.prims.push(Prim::Fill(
            r,
            4.0,
            mix_color(e.color, alpha, boost),
        ));
        self.prims.push(Prim::Fill(
            rect(r.left, r.top, r.left + 3.0, r.bottom),
            1.5,
            bar_color(e.color, alpha, boost),
        ));
        if short {
            let inner = rect(r.left + 2.0, r.top, r.right - 2.0, r.top + 10.0);
            self.text(inner, e.title.clone(), Font::Micro, white(alpha));
        } else {
            let inner_l = if split { r.left + 5.0 } else { r.left + 8.0 };
            let inner_r = if split { r.right - 2.0 } else { r.right - 4.0 };
            let inner_w = (inner_r - inner_l).max(1.0);
            let line_h = gfx.para_height(title_font, "Ag", 500.0);
            let time_h = gfx.para_height(Font::Tiny, "0:00", 500.0);
            let avail = height - (pad_top + 2.0);
            let mut show_time = timed && dur >= 60 && count == 1;
            let mut lines = if show_time {
                (((avail - time_h) / line_h).floor()).max(1.0) as usize
            } else {
                ((avail / line_h).floor()).max(1.0) as usize
            };
            if show_time
                && height < 50.0
                && !fits(gfx, title_font, &e.title, inner_w, lines, line_h)
            {
                show_time = false;
                lines = ((avail / line_h).floor()).max(1.0) as usize;
            }
            let title_y = r.top + pad_top;
            if lines == 1 {
                self.text(
                    rect(inner_l, title_y, inner_r, title_y + line_h),
                    e.title.clone(),
                    title_font,
                    white(alpha),
                );
            } else {
                let shown = fit_wrapped(gfx, title_font, &e.title, inner_w, lines, line_h);
                self.para(
                    rect(inner_l, title_y, inner_r, title_y + lines as f32 * line_h),
                    shown,
                    title_font,
                    white(alpha),
                );
            }
            if show_time {
                let ty = title_y + lines as f32 * line_h;
                self.text(
                    rect(inner_l, ty, inner_r, ty + time_h),
                    format!("{} – {}", crate::data::hm(e.start), crate::data::hm(e.end)),
                    Font::Tiny,
                    [EVENT_TIME[0], EVENT_TIME[1], EVENT_TIME[2], EVENT_TIME[3] * alpha],
                );
            }
        }
        if hover {
            self.prims
                .push(Prim::Stroke(r, 4.0, white(144.0 / 255.0)));
        }
        // Resize handles: thin bars hugging the outer edges, so the title in the
        // middle of the block stays clear. Short (15 min) blocks have none.
        if hover && timed && !e.readonly && height >= week_drag::MIN_HANDLE_H {
            let band = week_drag::handle_band(height);
            let inset = ((r.right - r.left) * 0.36).max(6.0);
            let l = r.left + inset;
            let rr = r.right - inset;
            if rr > l {
                let ty = r.top + (band * 0.5).min(1.5);
                let by = r.bottom - (band * 0.5).min(1.5);
                self.prims
                    .push(Prim::Fill(rect(l, ty - 0.5, rr, ty + 0.5), 0.0, white(0.88)));
                self.prims
                    .push(Prim::Fill(rect(l, by - 0.5, rr, by + 0.5), 0.0, white(0.88)));
            }
        }
        self.prims.push(Prim::PopClip);
        r
    }

    /// Cursor the week view wants under `self.mouse` (or while dragging).
    fn cursor_for(&self, overlay: Option<&week_drag::Overlay>) -> Cursor {
        if let Some(ov) = overlay {
            return if ov.kind == DragKind::Move {
                Cursor::Move
            } else {
                Cursor::Resize
            };
        }
        let Some((mx, my)) = self.mouse else {
            return Cursor::Arrow;
        };
        for b in self.week_boxes.iter().rev() {
            if !b.contains(mx, my) {
                continue;
            }
            if b.readonly {
                return Cursor::Arrow;
            }
            if !b.all_day && week_drag::handle_at(b, (mx, my)).is_some() {
                return Cursor::Resize;
            }
            return Cursor::Move;
        }
        Cursor::Arrow
    }

    /// Ghost, dashed drop slot and time readout for an active drag.
    fn draw_week_overlay(&mut self, gfx: &Gfx, ov: &week_drag::Overlay) {
        // Timed blocks follow the scrollable grid; all-day blocks live in the band.
        let vp = if ov.all_day {
            rect(0.0, super::HEAD_H, self.width(), self.week_geom.vp_top)
        } else {
            rect(0.0, self.week_geom.vp_top, self.width(), self.height)
        };
        self.prims.push(Prim::PushClip(vp));
        self.dashed_rect(ov.target);
        let g = ov.ghost;
        self.prims.push(Prim::Fill(
            rect(g.left - 1.0, g.top + 1.0, g.right + 1.0, g.bottom + 2.0),
            4.0,
            [0.0, 0.0, 0.0, 0.22],
        ));
        let bg = overlay_bg(ov.color);
        self.prims.push(Prim::Fill(g, 4.0, bg));
        self.prims.push(Prim::Fill(
            rect(g.left, g.top, g.left + 3.0, g.bottom),
            1.5,
            bar_color(ov.color, 1.0, 1.0),
        ));
        let height = g.bottom - g.top;
        let width = g.right - g.left;
        let split = width < self.week_geom.col_w * 0.75;
        if ov.all_day {
            self.text(
                rect(g.left + 8.0, g.top + 1.0, g.right - 4.0, g.top + 16.0),
                ov.title.clone(),
                Font::EventTitle,
                white(1.0),
            );
        } else if height <= 14.0 {
            self.text(
                rect(g.left + 4.0, g.top, g.right - 2.0, g.top + 10.0),
                ov.title.clone(),
                Font::Micro,
                white(1.0),
            );
        } else {
            let font = if split {
                Font::Tiny
            } else {
                Font::EventTitle
            };
            let left = g.left + if split { 6.0 } else { 8.0 };
            let inner_w = (g.right - 3.0 - left).max(1.0);
            let line_h = gfx.para_height(font, "Ag", 500.0);
            let lines = (((height - 5.0) / line_h).floor()).max(1.0) as usize;
            let shown = fit_wrapped(gfx, font, &ov.title, inner_w, lines, line_h);
            let top = g.top + if split { 1.0 } else { 2.0 };
            if lines == 1 {
                self.text(
                    rect(left, top, left + inner_w, top + line_h),
                    shown,
                    font,
                    white(1.0),
                );
            } else {
                self.para(
                    rect(left, top, left + inner_w, top + lines as f32 * line_h),
                    shown,
                    font,
                    white(1.0),
                );
            }
        }
        self.prims.push(Prim::PopClip);
        let lw = gfx.measure(Font::Small, &ov.label);
        let bw = lw + 16.0;
        let bh = 22.0;
        let x = (ov.pointer.0 + 50.0).clamp(4.0, (self.width() - 4.0 - bw).max(4.0));
        let y = (ov.pointer.1 - 37.0).clamp(48.0, (self.height - 4.0 - bh).max(48.0));
        let r = rect(x, y, x + bw, y + bh);
        self.prims.push(Prim::Fill(
            r,
            5.0,
            [32.0 / 255.0, 32.0 / 255.0, 33.0 / 255.0, 1.0],
        ));
        self.prims.push(Prim::Stroke(r, 5.0, white(54.0 / 255.0)));
        self.text(
            rect(x + 8.0, y + 4.0, x + bw - 8.0, y + 18.0),
            ov.label.clone(),
            Font::Small,
            white(1.0),
        );
    }

    fn dashed_rect(&mut self, r: D2D_RECT_F) {
        if r.bottom - r.top < 2.0 || r.right - r.left < 2.0 {
            return;
        }
        let c = white(0.9);
        let step = 7.0;
        let mut x = r.left;
        while x < r.right {
            let x2 = (x + 4.0).min(r.right);
            self.prims.push(Prim::Fill(rect(x, r.top, x2, r.top + 1.0), 0.0, c));
            self.prims
                .push(Prim::Fill(rect(x, r.bottom - 1.0, x2, r.bottom), 0.0, c));
            x += step;
        }
        let mut y = r.top;
        while y < r.bottom {
            let y2 = (y + 4.0).min(r.bottom);
            self.prims.push(Prim::Fill(rect(r.left, y, r.left + 1.0, y2), 0.0, c));
            self.prims
                .push(Prim::Fill(rect(r.right - 1.0, y, r.right, y2), 0.0, c));
            y += step;
        }
    }

    /// Modal question for recurring events: Cancel / This event / All events.
    fn draw_week_prompt(&mut self, gfx: &Gfx, p: &crate::week_actions::Prompt) {
        let w = self.width();
        let h = self.height;
        self.in_content = false;
        self.prims
            .push(Prim::Fill(rect(0.0, 0.0, w, h), 0.0, [0.0, 0.0, 0.0, 0.31]));
        let labels = crate::week_actions::PROMPT_LABELS;
        let bw: Vec<f32> = labels
            .iter()
            .map(|s| gfx.measure(Font::Small, s) + 18.0)
            .collect();
        let gap = 8.0;
        let btn_h = 28.0;
        let btns_w: f32 = bw.iter().sum::<f32>() + gap * 2.0;
        let tw = gfx.measure(Font::BodyBold, &p.title);
        let dw = gfx.measure(Font::Small, &p.detail);
        let inner_w = tw.max(dw).max(btns_w);
        let box_w = (inner_w + 32.0).ceil();
        let box_h = 16.0 + 19.0 + 4.0 + 17.0 + 12.0 + btn_h + 16.0;
        let x = ((w - box_w) / 2.0).floor();
        let y = ((h - box_h) / 2.0 - 8.0).floor();
        let r = rect(x, y, x + box_w, y + box_h);
        self.prims.push(Prim::Fill(
            rect(r.left - 1.0, r.top - 1.0, r.right + 1.0, r.bottom + 1.0),
            9.0,
            white(0.12),
        ));
        self.prims
            .push(Prim::Fill(r, 8.0, [41.0 / 255.0, 41.0 / 255.0, 42.0 / 255.0, 1.0]));
        self.prims.push(Prim::Stroke(r, 8.0, white(0.13)));
        self.text(
            rect(x + 16.0, y + 14.0, x + box_w - 16.0, y + 33.0),
            p.title.clone(),
            Font::BodyBold,
            white(1.0),
        );
        self.text(
            rect(x + 16.0, y + 37.0, x + box_w - 16.0, y + 54.0),
            p.detail.clone(),
            Font::Small,
            white(0.85),
        );
        let mut bx = x + 16.0;
        let by = y + box_h - 16.0 - btn_h;
        let mut buttons = [rect(0.0, 0.0, 0.0, 0.0); 3];
        for (i, label) in labels.iter().enumerate() {
            let br = rect(bx, by, bx + bw[i], by + btn_h);
            buttons[i] = br;
            let on = self.hov(&br);
            if on {
                self.prims.push(Prim::Fill(br, 4.0, white(0.08)));
            }
            if p.focus == i {
                self.prims.push(Prim::Stroke(br, 4.0, white(0.85)));
                self.prims
                    .push(Prim::Stroke(rect(br.left + 1.0, br.top + 1.0, br.right - 1.0, br.bottom - 1.0), 3.0, white(0.85)));
            }
            self.text(
                rect(bx + 9.0, by, bx + bw[i] - 4.0, by + btn_h),
                *label,
                Font::Small,
                rgb(0x92d8ff, 1.0),
            );
            self.hit(br, Hit::WeekPrompt(i as u8));
            bx += bw[i] + gap;
        }
        if let Some(state) = self.week_ui.prompt.as_mut() {
            state.buttons = buttons;
        }
    }
}

/// `color-mix(in srgb, <event> 40%, #202020)` for the follow block.
fn overlay_bg(hex: u32) -> Color {
    let c = scale_color(hex, 1.0);
    let base = 32.0 / 255.0;
    [
        0.4 * c[0] + 0.6 * base,
        0.4 * c[1] + 0.6 * base,
        0.4 * c[2] + 0.6 * base,
        1.0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::days_from_civil;

    #[test]
    fn week_starts_on_monday_and_titles_match_c1() {
        let today = days_from_civil(2026, 12, 15);
        let monday = monday_of(today);
        assert_eq!(today - monday, 1);
        assert_eq!(short_weekday(monday), "Mon");
        assert_eq!(week_title(today), "Dec 14 – 20");
        assert_eq!(short_day_title(today), "Tue, Dec 15");
        assert_eq!(week_title(days_from_civil(2026, 12, 30)), "Dec 28 – Jan 3");
    }

    #[test]
    fn overlap_lanes_match_prototype() {
        let items = vec![
            LaneItem { start: 480.0, end: 570.0, index: 0 },
            LaneItem { start: 540.0, end: 600.0, index: 1 },
            LaneItem { start: 600.0, end: 675.0, index: 2 },
            LaneItem { start: 660.0, end: 705.0, index: 3 },
            LaneItem { start: 720.0, end: 780.0, index: 4 },
        ];
        let p = lanes(&items);
        let get = |idx: usize| *p.iter().find(|x| x.index == idx).unwrap();
        assert_eq!(get(0), LanePlace { index: 0, lane: 0, count: 2 });
        assert_eq!(get(1), LanePlace { index: 1, lane: 1, count: 2 });
        assert_eq!(get(2), LanePlace { index: 2, lane: 0, count: 2 });
        assert_eq!(get(3), LanePlace { index: 3, lane: 1, count: 2 });
        assert_eq!(get(4), LanePlace { index: 4, lane: 0, count: 1 });
        assert!(lanes(&[]).is_empty());
    }

    #[test]
    fn geometry_maps_pointer_to_day_and_minutes() {
        let g = WeekGeom {
            week_start: 100,
            scroll: 344.0,
            ..WeekGeom::default()
        };
        assert_eq!(g.day_at(52.0), Some(100));
        assert_eq!(g.day_at(52.0 + 3.5 * g.col_w), Some(103));
        assert_eq!(g.day_at(51.9), None);
        assert_eq!(g.day_at(820.0), Some(106));
        assert_eq!(g.day_at(830.0), None);
        assert_eq!(g.col_of_day(106), Some(6));
        let y = g.screen_y(510.0);
        assert!((g.minutes_at(y) - 510.0).abs() < 0.01);
    }

    #[test]
    fn heights_and_band_match_prototype() {
        assert_eq!(event_height(0), 21.0);
        assert_eq!(event_height(15), 10.0);
        assert!((event_height(30) - 20.5).abs() < 0.001);
        assert!((event_height(60) - 42.0).abs() < 0.001);
        assert!((event_height(45) - 31.25).abs() < 0.001);
        assert_eq!(all_day_band_h(0), 64.0);
        assert_eq!(all_day_band_h(1), 64.0);
        assert_eq!(all_day_band_h(2), 87.0);
        assert_eq!(all_day_band_h(5), 133.0);
    }

    #[test]
    fn mixed_colors_use_base_and_alpha() {
        let c = mix_color(0x4285f4, 0.62, 1.0);
        assert!((c[3] - 0.62).abs() < 0.001);
        let r = 0.31 * (0x42 as f32 / 255.0) + 0.69 * (34.0 / 255.0);
        assert!((c[0] - r).abs() < 0.001);
        let d = mix_color(0x4285f4, 1.0, 1.24);
        assert!(d[0] > c[0]);
    }
}
