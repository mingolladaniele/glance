#![allow(dead_code, unused_imports)]

#[path = "../src/config.rs"]
mod config;
#[path = "../src/data.rs"]
mod data;
#[path = "../src/events.rs"]
mod events;
#[path = "../src/form.rs"]
mod form;
#[path = "../src/google.rs"]
mod google;
#[path = "../src/icon.rs"]
mod icon;
#[path = "../src/layout.rs"]
mod layout;
#[path = "../src/mock.rs"]
mod mock;
#[path = "../src/net.rs"]
mod net;
#[path = "../src/secure.rs"]
mod secure;
#[path = "../src/sync.rs"]
mod sync;
#[path = "../src/sys.rs"]
mod sys;
#[path = "../src/todoist.rs"]
mod todoist;
#[path = "../src/ui.rs"]
mod ui;
#[path = "../src/week_actions.rs"]
mod week_actions;
#[path = "../src/week_drag.rs"]
mod week_drag;
#[path = "../src/week_live.rs"]
mod week_live;

use std::path::PathBuf;

use form::{Act, Form, Other, FORM_W};
use ui::{Font, Hit, Panel, ViewMode};
use windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U;

const DPI: f32 = 120.0;

struct Qa {
    gfx: ui::Gfx,
    panel: Panel,
    form: Option<Form>,
    drag: week_drag::Drag,
    out: PathBuf,
    fails: Vec<String>,
    seq: u64,
}

impl Qa {
    fn new(out: PathBuf) -> Self {
        std::fs::create_dir_all(&out).ok();
        let gfx = ui::Gfx::new().expect("gfx");
        let mut panel = Panel::default();
        panel.week_scroll = ui::week::DEFAULT_SCROLL;
        panel.mock = true;
        panel.events = mock::store();
        panel.today = mock::today();
        panel.now = mock::now_minutes();
        panel.day = mock::today();
        panel.mode = ViewMode::Week;
        Qa {
            gfx,
            panel,
            form: None,
            drag: week_drag::Drag::default(),
            out,
            fails: Vec::new(),
            seq: 0,
        }
    }

    fn check(&mut self, ok: bool, what: &str) {
        if ok {
            println!("PASS {what}");
        } else {
            println!("FAIL {what}");
            self.fails.push(what.to_string());
        }
    }

    fn build(&mut self) {
        self.panel.build(&self.gfx);
    }

    fn snap(&mut self, name: &str) {
        self.build();
        let (prims, clip) = self.panel.scene();
        let s = self.panel.width() / 840.0 * DPI / 96.0;
        let size = D2D_SIZE_U {
            width: (self.panel.width() * DPI / 96.0).ceil() as u32,
            height: (self.panel.height * s).ceil() as u32,
        };
        let path = self.out.join(format!("{name}-panel.bmp"));
        self.gfx
            .render_to_bmp(prims, clip, size, DPI, path.to_str().unwrap())
            .expect("render panel");
        if let Some(day) = self.form.as_ref().map(|f| f.day) {
            let others = self.others(day);
            let f = self.form.as_mut().unwrap();
            f.build(&self.gfx, None, &others);
            let clip = ui::rect(0.0, 0.0, FORM_W, 10000.0);
            let size = D2D_SIZE_U {
                width: (FORM_W * DPI / 96.0).ceil() as u32,
                height: (f.height * DPI / 96.0).ceil() as u32,
            };
            let path = self.out.join(format!("{name}-form.bmp"));
            self.gfx
                .render_to_bmp(&f.prims, clip, size, DPI, path.to_str().unwrap())
                .expect("render form");
        }
    }

    fn others(&self, day: i32) -> Vec<Other> {
        self.panel
            .events
            .on(day)
            .into_iter()
            .enumerate()
            .map(|(idx, e)| Other {
                id: Some(e.id.clone()),
                idx,
                start: if e.all_day { 0 } else { e.start },
                end: if e.all_day { 1440 } else { e.end },
                title: e.title.clone(),
                all_day: e.all_day,
            })
            .collect()
    }

    fn box_of(&mut self, id: &str) -> ui::week::WeekBox {
        self.build();
        self.panel
            .week_boxes
            .iter()
            .find(|b| b.id == id)
            .cloned()
            .unwrap_or_else(|| panic!("no box {id}"))
    }

    fn center(&mut self, id: &str) -> (f32, f32) {
        let b = self.box_of(id);
        (
            (b.rect.left + b.rect.right) / 2.0,
            (b.rect.top + b.rect.bottom) / 2.0,
        )
    }

    fn edge(&mut self, id: &str, top: bool) -> (f32, f32) {
        let b = self.box_of(id);
        let band = week_drag::handle_band(b.rect.bottom - b.rect.top);
        let y = if top {
            b.rect.top + band * 0.5
        } else {
            b.rect.bottom - band * 0.5
        };
        ((b.rect.left + b.rect.right) / 2.0, y)
    }

    fn hover(&mut self, pos: (f32, f32)) {
        self.panel.mouse = Some(pos);
        self.build();
    }

    fn pump_open(&mut self) {
        let Some(req) = week_actions::take_open(&mut self.panel) else {
            return;
        };
        self.seq += 1;
        let seq = self.seq;
        let cals = self.panel.calendars();
        match req {
            week_actions::Open::Edit { id, .. } => {
                let Some(c) = self.panel.events.get(&id).cloned() else {
                    return;
                };
                let ev = c.to_data();
                self.form = Some(Form::edit(&ev, c.day, 0, cals, seq));
            }
            week_actions::Open::New { day, start } => {
                let others = self.others(day);
                let (start, end) = week_actions::new_event_range(start);
                let mut f = Form::new_event(
                    day,
                    self.panel.today,
                    self.panel.now,
                    &others,
                    cals,
                    seq,
                );
                f.start = start;
                f.end = end;
                self.form = Some(f);
            }
        }
    }

    fn click(&mut self, pos: (f32, f32)) {
        self.panel.mouse = Some(pos);
        self.build();
        let hit = self.panel.hits_at(Some(pos)).last().copied();
        if self.panel.week_ui.prompt.is_some() {
            if let Some(Hit::WeekPrompt(i)) = hit {
                week_actions::resolve_prompt(&mut self.panel, i);
                self.pump_open();
                self.build();
            }
            return;
        }
        self.panel.focus = hit == Some(Hit::Add);
        let mode = self.panel.mode;
        if mode == ViewMode::Week && week_actions::click(&mut self.panel, pos) {
            self.pump_open();
            self.build();
            return;
        }
        match hit {
            Some(Hit::Prev) => self.panel.day -= 7,
            Some(Hit::Next) => self.panel.day += 7,
            Some(Hit::Today) => self.panel.day = self.panel.today,
            Some(Hit::ModeDay) => self.panel.mode = ViewMode::Day,
            Some(Hit::ModeWeek) => self.panel.mode = ViewMode::Week,
            Some(Hit::WeekDay(day)) => {
                self.panel.mode = ViewMode::Day;
                self.panel.day = day;
            }
            Some(Hit::WeekPrompt(i)) => {
                week_actions::resolve_prompt(&mut self.panel, i);
                self.pump_open();
            }
            _ => {}
        }
        self.build();
    }

    fn press(&mut self, pos: (f32, f32)) {
        self.panel.mouse = Some(pos);
        self.build();
        if self.panel.mode == ViewMode::Week && self.drag.pointer_down(&self.panel, pos) {
            return;
        }
        self.panel.focus = false;
        self.click(pos);
    }

    fn move_to(&mut self, pos: (f32, f32)) -> bool {
        self.panel.mouse = Some(pos);
        let changed = self.drag.pointer_move(&mut self.panel, pos);
        if changed {
            self.build();
        }
        changed
    }

    fn release(&mut self, pos: (f32, f32)) {
        if !self.drag.active() {
            return;
        }
        self.panel.mouse = Some(pos);
        let changed = self.drag.pointer_up(&mut self.panel, pos);
        self.pump_open();
        if changed {
            self.build();
        }
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.press(from);
        if !self.drag.active() {
            return;
        }
        let steps = 8;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let p = (
                from.0 + (to.0 - from.0) * t,
                from.1 + (to.1 - from.1) * t,
            );
            self.move_to(p);
        }
    }

    fn rclick(&mut self, pos: (f32, f32)) {
        self.panel.mouse = Some(pos);
        self.build();
        if self.panel.week_ui.prompt.is_some() {
            week_actions::cancel_prompt(&mut self.panel);
            self.build();
            return;
        }
        if self.panel.week_ui.menu.is_some() {
            week_actions::dismiss(&mut self.panel);
            self.build();
            return;
        }
        if week_actions::context_menu(&mut self.panel, Some(pos)) {
            self.pump_open();
            self.build();
        }
    }

    fn key(&mut self, vk: u16) {
        if vk == 0x1b && self.drag.cancel(&mut self.panel) {
            self.build();
            return;
        }
        if self.panel.mode == ViewMode::Week && week_actions::key(&mut self.panel, vk) {
            self.pump_open();
            self.build();
            return;
        }
        if vk == 0x1b {
            if let Some(f) = self.form.as_mut() {
                if f.escape() == Act::Close {
                    self.form = None;
                } else {
                    self.build();
                }
            }
            self.build();
        }
    }

    fn form_key(&mut self, vk: u16) {
        let Some(f) = self.form.as_mut() else {
            return;
        };
        let act = match vk {
            0x1b => f.escape(),
            0x09 => {
                f.tab(false);
                Act::Redraw
            }
            0x0d => f.enter(false),
            _ => Act::None,
        };
        match act {
            Act::Close => self.form = None,
            Act::None => {}
            _ => {}
        }
        self.build();
    }

    fn save_form(&mut self, title: Option<&str>) {
        let Some(f) = self.form.as_mut() else {
            return;
        };
        if let Some(t) = title {
            f.title = t.to_string();
            f.dirty = true;
        }
        let day = f.day;
        let title = f.title.trim().to_string();
        let start = if f.all_day { 0 } else { f.start };
        let end = if f.all_day { 1440 } else { f.end.min(1440) };
        let week = self.panel.mode == ViewMode::Week;
        if week {
            week_actions::form_before(&mut self.panel);
        }
        let created = f.id.is_none();
        let new_id = if let Some(id) = f.id.clone() {
            let patch = events::EventPatch {
                title: Some(title),
                day: Some(f.day),
                start: Some(start),
                end: Some(end),
                all_day: Some(f.all_day),
                color: Some(f.color),
                calendar: Some(f.cal.clone()),
                notes: Some(f.notes.clone()),
            };
            let _ = self
                .panel
                .events
                .update_event(&id, patch, events::Scope::This);
            Some(id)
        } else {
            Some(self.panel.events.create(events::NewEvent {
                title,
                day: f.day,
                start,
                end,
                all_day: f.all_day,
                color: f.color,
                calendar: f.cal.clone(),
                notes: f.notes.clone(),
            }))
        };
        if week {
            let text = if created { "Created" } else { "Saved" };
            week_actions::form_after(&mut self.panel, text, new_id.as_deref());
        }
        self.form = None;
        self.panel.day = day;
        self.build();
    }

    fn esc_form(&mut self) {
        self.key(0x1b);
    }

    fn undo_click(&mut self) {
        self.build();
        let r = self.panel.week_ui.undo_rect.expect("undo rect");
        self.click(((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0));
    }

    fn prompt_button(&mut self, i: usize) -> (f32, f32) {
        self.build();
        let p = self.panel.week_ui.prompt.as_ref().expect("prompt");
        let r = p.buttons[i];
        ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
    }

    fn menu_item(&mut self, i: usize) -> (f32, f32) {
        self.build();
        let m = self.panel.week_ui.menu.as_ref().expect("menu");
        let r = m.item_rect(i);
        ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
    }

    fn header_center(&mut self, label: &str) -> (f32, f32) {
        let w = self.panel.width();
        let right = w - 8.0;
        let next_l = right - 28.0;
        let tw = self.gfx.measure(Font::Small, "Today") + 16.0;
        let today_l = next_l - tw;
        let prev_l = today_l - 28.0;
        let nav_end = prev_l - 6.0;
        let mw = |s: &str| {
            self.gfx
                .measure(Font::Small, s)
                .max(self.gfx.measure(Font::SmallBold, s))
                + 16.0
        };
        let ww = mw("Week").max(28.0);
        let dw = mw("Day").max(28.0);
        let week_l = nav_end - ww;
        let day_l = week_l - dw;
        match label {
            "Day" => ((day_l + week_l) / 2.0, 24.0),
            "Week" => ((week_l + nav_end) / 2.0, 24.0),
            "Prev" => ((prev_l + today_l) / 2.0, 24.0),
            "Today" => ((today_l + next_l) / 2.0, 24.0),
            "Next" => ((next_l + right) / 2.0, 24.0),
            _ => (0.0, 0.0),
        }
    }

    fn ev(&self, id: &str) -> events::CalEvent {
        self.panel.events.get(id).cloned().unwrap_or_else(|| panic!("no event {id}"))
    }
}

fn main() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        );
    }
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "qa-c1".into());
    let mut q = Qa::new(PathBuf::from(out));

    // 00 initial week
    q.hover((400.0, 40.0));
    q.panel.mouse = None;
    q.snap("00-week");
    q.check(q.panel.mode == ViewMode::Week, "starts in week mode");

    // 01 hover event: resize bars and cursor
    let sync = q.center("mock-product-sync");
    q.hover(sync);
    q.check(
        q.panel.week_cursor == ui::week::Cursor::Move,
        "hover timed event sets move cursor",
    );
    q.snap("01-hover");
    let top = q.edge("mock-product-sync", true);
    q.hover(top);
    q.check(
        q.panel.week_cursor == ui::week::Cursor::Resize,
        "hover top edge sets resize cursor",
    );
    q.snap("01b-hover-edge");

    // 02 drag move Product sync Tue 16:00 -> Wed 11:00
    let before = q.ev("mock-product-sync");
    let dst = (q.box_of("mock-product-sync").rect.left - 111.0 + 60.0, 0.0);
    let _ = dst;
    // target: Wed column center at 11:00 => grab offset from center preserved
    let b = q.box_of("mock-product-sync");
    let grab_dy = (b.rect.top + b.rect.bottom) / 2.0 - b.rect.top;
    let geom = q.panel.week_geom;
    let target_y = geom.screen_y(660.0) + grab_dy;
    let target = (geom.col_x(2) + geom.col_w / 2.0, target_y);
    q.press(sync);
    q.check(q.drag.active(), "press on editable event arms drag");
    for i in 1..=8 {
        let t = i as f32 / 8.0;
        let p = (
            sync.0 + (target.0 - sync.0) * t,
            sync.1 + (target.1 - sync.1) * t,
        );
        q.move_to(p);
    }
    q.check(q.panel.week_overlay.is_some(), "drag shows overlay");
    q.snap("02-drag-overlay");
    q.release(target);
    let after = q.ev("mock-product-sync");
    q.check(
        after.day == before.day + 1 && after.start == 660,
        &format!("drag moves event to Wed 11:00 (got day+{} start {})", after.day - before.day, after.start),
    );
    q.check(
        q.panel.week_ui.status.as_deref().is_some_and(|s| s.starts_with("Moved to Wed")),
        &format!("drag status line: {:?}", q.panel.week_ui.status),
    );
    q.snap("03-moved-status");
    q.undo_click();
    let back = q.ev("mock-product-sync");
    q.check(
        back.day == before.day && back.start == before.start && back.end == before.end,
        "undo restores moved event",
    );
    q.check(q.panel.week_ui.status.is_none(), "undo clears status");
    q.snap("04-undo");

    // 05 resize bottom edge Accessibility 14:00-15:30 -> 16:00
    let bottom = q.edge("mock-accessibility", false);
    let b = q.box_of("mock-accessibility");
    let geom = q.panel.week_geom;
    let end_target = (
        (b.rect.left + b.rect.right) / 2.0,
        geom.screen_y(960.0) - 0.5,
    );
    q.press(bottom);
    q.check(q.drag.active(), "press on bottom edge arms resize");
    for i in 1..=8 {
        let t = i as f32 / 8.0;
        q.move_to((
            bottom.0 + (end_target.0 - bottom.0) * t,
            bottom.1 + (end_target.1 - bottom.1) * t,
        ));
    }
    q.check(q.panel.week_overlay.is_some(), "resize shows overlay");
    q.snap("05-resize-bottom-overlay");
    q.release(end_target);
    let r = q.ev("mock-accessibility");
    q.check(
        r.start == 840 && r.end == 960,
        &format!("bottom resize sets 14:00-16:00 (got {}-{})", r.start, r.end),
    );
    q.check(
        q.panel.week_ui.status.as_deref().is_some_and(|s| s.starts_with("Resized")),
        &format!("resize bottom status: {:?}", q.panel.week_ui.status),
    );
    q.snap("06-resize-bottom-status");
    q.undo_click();
    let r = q.ev("mock-accessibility");
    q.check((r.start, r.end) == (840, 930), "undo restores bottom resize");
    q.snap("07-resize-bottom-undo");

    // 08 resize top edge Product sync 16:00 -> 15:30
    let top = q.edge("mock-product-sync", true);
    let b = q.box_of("mock-product-sync");
    let geom = q.panel.week_geom;
    let start_target = (
        (b.rect.left + b.rect.right) / 2.0,
        geom.screen_y(930.0) + 0.5,
    );
    q.press(top);
    for i in 1..=8 {
        let t = i as f32 / 8.0;
        q.move_to((
            top.0 + (start_target.0 - top.0) * t,
            top.1 + (start_target.1 - top.1) * t,
        ));
    }
    q.check(q.panel.week_overlay.is_some(), "top resize shows overlay");
    q.snap("08-resize-top-overlay");
    q.release(start_target);
    let r = q.ev("mock-product-sync");
    q.check(
        (r.start, r.end) == (930, 1005),
        &format!("top resize sets 15:30-16:45 (got {}-{})", r.start, r.end),
    );
    q.snap("09-resize-top-status");
    q.undo_click();
    let r = q.ev("mock-product-sync");
    q.check((r.start, r.end) == (960, 1005), "undo restores top resize");
    q.snap("10-resize-top-undo");

    // 11 recurring scope prompt from drag of Team stand-up
    let start = q.center("mock-standup-w1-tue");
    let b = q.box_of("mock-standup-w1-tue");
    let geom = q.panel.week_geom;
    let grab_dy = (b.rect.top + b.rect.bottom) / 2.0 - b.rect.top;
    let target = (
        geom.col_x(2) + geom.col_w / 2.0,
        geom.screen_y(600.0) + grab_dy,
    );
    q.press(start);
    q.check(q.drag.active(), "press on recurring event arms drag");
    for i in 1..=8 {
        let t = i as f32 / 8.0;
        q.move_to((
            start.0 + (target.0 - start.0) * t,
            start.1 + (target.1 - start.1) * t,
        ));
    }
    q.release(target);
    q.build();
    q.check(
        q.panel.week_ui.prompt.is_some(),
        "dropping recurring event raises scope prompt",
    );
    q.check(q.panel.week_ui.status.is_none(), "no status yet while prompt is open");
    q.snap("11-scope-prompt");
    let this_btn = q.prompt_button(1);
    q.click(this_btn);
    let r = q.ev("mock-standup-w1-tue");
    let other = q.ev("mock-standup-w2");
    q.check(
        r.day == mock::today() + 1 && r.start == 600,
        &format!("This event moves only w1 (day+{} start {})", r.day - mock::today(), r.start),
    );
    q.check(other.start == 510, "This event leaves next week occurrence alone");
    q.check(
        q.panel.week_ui.status.as_deref().is_some_and(|s| s.starts_with("Moved to Wed")),
        &format!("scope-this status: {:?}", q.panel.week_ui.status),
    );
    q.snap("12-scope-this-status");
    q.undo_click();
    let r = q.ev("mock-standup-w1-tue");
    q.check((r.day, r.start) == (mock::today(), 510), "undo restores recurring move (this)");
    q.snap("13-scope-this-undo");

    // 14 recurring All events
    let start = q.center("mock-standup-w1-tue");
    let b = q.box_of("mock-standup-w1-tue");
    let geom = q.panel.week_geom;
    let grab_dy = (b.rect.top + b.rect.bottom) / 2.0 - b.rect.top;
    let target = (
        geom.col_x(2) + geom.col_w / 2.0,
        geom.screen_y(600.0) + grab_dy,
    );
    q.drag(start, target);
    q.release(target);
    q.build();
    q.check(q.panel.week_ui.prompt.is_some(), "recurring prompt raised again");
    let all_btn = q.prompt_button(2);
    q.click(all_btn);
    let a = q.ev("mock-standup-w1-tue");
    let b2 = q.ev("mock-standup-w2");
    let c = q.ev("mock-standup-w3");
    q.check(
        a.day == mock::today() + 1 && a.start == 600,
        &format!("All events moves w1 (day+{} start {})", a.day - mock::today(), a.start),
    );
    q.check(
        b2.start == 600 && b2.day == mock::today() + 8,
        &format!("All events moves w2 (day+{} start {})", b2.day - mock::today(), b2.start),
    );
    q.check(
        c.start == 600 && c.day == mock::today() + 15,
        &format!("All events moves w3 (day+{} start {})", c.day - mock::today(), c.start),
    );
    q.snap("14-scope-all-status");
    q.undo_click();
    let a = q.ev("mock-standup-w1-tue");
    let b2 = q.ev("mock-standup-w2");
    let c = q.ev("mock-standup-w3");
    q.check(
        (a.day, a.start) == (mock::today(), 510)
            && (b2.day, b2.start) == (mock::today() + 7, 510)
            && (c.day, c.start) == (mock::today() + 14, 510),
        "undo restores all recurring occurrences",
    );
    q.snap("15-scope-all-undo");

    // 16 read-only hover / drag / menu
    let ro = q.center("mock-research");
    q.hover(ro);
    q.check(
        q.panel.week_cursor == ui::week::Cursor::Arrow,
        "read-only hover keeps arrow cursor",
    );
    q.snap("16-readonly-hover");
    let before = q.ev("mock-research");
    q.press(ro);
    q.check(!q.drag.active(), "read-only event does not arm drag");
    q.panel.mouse = Some((ro.0 + 30.0, ro.1 + 40.0));
    let _ = q.drag.pointer_move(&mut q.panel, (ro.0 + 30.0, ro.1 + 40.0));
    q.release((ro.0 + 30.0, ro.1 + 40.0));
    let after = q.ev("mock-research");
    q.check(
        (after.day, after.start, after.end) == (before.day, before.start, before.end),
        "read-only drag attempt changes nothing",
    );
    q.check(q.panel.week_ui.sel.as_deref() == Some("mock-research"), "press selects read-only event");
    q.snap("17-readonly-press");
    q.rclick(ro);
    q.build();
    let items: Vec<_> = q
        .panel
        .week_ui
        .menu
        .as_ref()
        .map(|m| m.items.clone())
        .unwrap_or_default();
    q.check(
        items == vec![week_actions::Action::Duplicate],
        &format!("read-only menu only offers Duplicate: {items:?}"),
    );
    q.snap("18-readonly-menu");
    q.key(0x1b);
    q.check(q.panel.week_ui.menu.is_none(), "Esc closes menu");
    q.check(q.panel.week_ui.sel.is_some(), "Esc on menu keeps selection");
    q.key(0x1b);
    q.check(q.panel.week_ui.sel.is_none(), "second Esc clears selection");
    q.snap("19-selection-cleared");

    // 20 all-day move Marta Tue -> Thu
    let marta = q.center("mock-marta");
    let geom = q.panel.week_geom;
    let target = (geom.col_x(3) + geom.col_w / 2.0, marta.1);
    q.drag(marta, target);
    q.check(q.panel.week_overlay.is_some(), "all-day drag shows overlay");
    q.snap("20-allday-overlay");
    q.release(target);
    let m = q.ev("mock-marta");
    q.check(
        m.day == mock::today() + 2 && m.all_day,
        &format!("all-day moves to Thu (day+{})", m.day - mock::today()),
    );
    q.snap("21-allday-moved-status");
    q.undo_click();
    let m = q.ev("mock-marta");
    q.check(
        m.day == mock::today(),
        &format!("undo restores all-day (day+{} status {:?})", m.day - mock::today(), q.panel.week_ui.status),
    );
    q.snap("22-allday-undo");

    // 23 double click event opens edit form
    let sync_c = q.center("mock-product-sync");
    q.panel.mouse = Some(sync_c);
    q.build();
    week_actions::double_click(&mut q.panel, sync_c);
    q.pump_open();
    q.build();
    q.check(
        q.form.as_ref().is_some_and(|f| f.mode == form::Mode::Edit && !f.title.is_empty()),
        "double click opens edit form",
    );
    q.check(!q.drag.active() && q.panel.week_overlay.is_none(), "double click never starts drag");
    q.snap("23-edit-form");
    q.form_key(0x1b);
    q.check(q.form.is_none(), "Esc closes edit form");
    q.snap("24-edit-form-closed");

    // 25 edit + save -> Saved status + undo
    q.panel.mouse = Some(sync_c);
    q.build();
    week_actions::double_click(&mut q.panel, sync_c);
    q.pump_open();
    q.build();
    q.save_form(Some("Product sync v2"));
    let e = q.ev("mock-product-sync");
    q.check(e.title == "Product sync v2", "form save updates title");
    q.check(
        q.panel.week_ui.status.as_deref() == Some("Saved"),
        &format!("save status: {:?}", q.panel.week_ui.status),
    );
    q.snap("25-saved-status");
    q.undo_click();
    let e = q.ev("mock-product-sync");
    q.check(e.title == "Product sync", "undo restores edited title");
    q.snap("26-saved-undo");

    // 27 double click empty slot creates
    let geom = q.panel.week_geom;
    let slot = (
        geom.col_x(2) + geom.col_w / 2.0,
        geom.screen_y(780.0),
    );
    q.panel.mouse = Some(slot);
    q.build();
    let handled = week_actions::double_click(&mut q.panel, slot);
    q.check(handled, "double click empty slot handled");
    q.pump_open();
    q.build();
    q.check(
        q.form.as_ref().is_some_and(|f| f.mode == form::Mode::New && f.start == 780),
        &format!(
            "double click empty slot opens new form at 13:00 ({:?})",
            q.form.as_ref().map(|f| (f.mode, f.start))
        ),
    );
    q.snap("27-new-form");
    q.save_form(Some("Team coffee"));
    let created = q
        .panel
        .events
        .on(mock::monday() + 2)
        .into_iter()
        .find(|e| e.title == "Team coffee")
        .cloned();
    q.check(created.is_some(), "new event created on Wed");
    q.check(
        q.panel.week_ui.status.as_deref() == Some("Created"),
        &format!("created status: {:?}", q.panel.week_ui.status),
    );
    q.snap("28-created-status");
    q.undo_click();
    let still = q
        .panel
        .events
        .on(mock::monday() + 2)
        .into_iter()
        .any(|e| e.title == "Team coffee");
    q.check(!still, "undo removes created event");
    q.snap("29-created-undo");

    // 30 right click event opens menu
    let sync_c = q.center("mock-product-sync");
    q.rclick(sync_c);
    q.build();
    let items: Vec<_> = q
        .panel
        .week_ui
        .menu
        .as_ref()
        .map(|m| m.items.clone())
        .unwrap_or_default();
    q.check(
        items == vec![
            week_actions::Action::Edit,
            week_actions::Action::Duplicate,
            week_actions::Action::Delete
        ],
        &format!("context menu items: {items:?}"),
    );
    q.check(!q.drag.active() && q.panel.week_overlay.is_none(), "right click never starts drag");
    q.snap("30-menu");
    // menu keyboard focus down
    q.key(0x28);
    q.check(
        q.panel.week_ui.menu.as_ref().is_some_and(|m| m.focus == 1),
        "Down moves menu focus",
    );
    q.snap("31-menu-focus");
    let dup = q.menu_item(1);
    q.click(dup);
    let count = q.panel.events.on(mock::today()).len();
    q.check(
        q.panel.week_ui.status.as_deref() == Some("Duplicated"),
        &format!("duplicate status: {:?}", q.panel.week_ui.status),
    );
    q.check(q.panel.events.all().len() > count && count >= 8, "duplicate ran");
    q.snap("32-duplicated-status");
    q.undo_click();
    q.check(
        q.panel.events.on(mock::today()).len() == 8,
        "undo removes duplicate",
    );
    q.snap("33-duplicated-undo");

    // 34 delete non-recurring via Del key on selection
    let sync_c = q.center("mock-product-sync");
    q.press(sync_c);
    q.release(sync_c);
    q.check(q.panel.week_ui.sel.as_deref() == Some("mock-product-sync"), "click selects event");
    q.snap("34-selection-ring");
    q.key(0x2e);
    q.check(q.panel.week_ui.status.as_deref() == Some("Deleted"), "Del shows Deleted status");
    q.check(q.panel.events.get("mock-product-sync").is_none(), "Del removes event");
    q.snap("35-deleted-status");
    q.undo_click();
    q.check(q.panel.events.get("mock-product-sync").is_some(), "undo restores deleted event");
    q.snap("36-deleted-undo");

    // 37 delete recurring: prompt, Esc cancel, then This
    let standup = q.center("mock-standup-w1-tue");
    q.press(standup);
    q.release(standup);
    q.key(0x2e);
    q.build();
    q.check(q.panel.week_ui.prompt.is_some(), "Del on recurring event opens shared prompt");
    q.snap("37-delete-prompt");
    q.key(0x1b);
    q.check(q.panel.week_ui.prompt.is_none(), "Esc cancels prompt");
    q.check(q.panel.events.get("mock-standup-w1-tue").is_some(), "cancel prompt keeps event");
    q.snap("38-delete-prompt-cancelled");
    q.key(0x2e);
    q.build();
    let this_btn = q.prompt_button(1);
    q.click(this_btn);
    q.check(q.panel.events.get("mock-standup-w1-tue").is_none(), "This event deletes only w1");
    q.check(q.panel.events.get("mock-standup-w2").is_some(), "This event keeps w2");
    q.snap("39-delete-this-status");
    q.undo_click();
    q.check(q.panel.events.get("mock-standup-w1-tue").is_some(), "undo restores deleted occurrence");
    let standup = q.center("mock-standup-w1-tue");
    q.press(standup);
    q.release(standup);
    q.key(0x2e);
    q.build();
    let all_btn = q.prompt_button(2);
    q.click(all_btn);
    q.check(
        q.panel.events.get("mock-standup-w1-tue").is_none()
            && q.panel.events.get("mock-standup-w2").is_none()
            && q.panel.events.get("mock-standup-w3").is_none(),
        "All events deletes all occurrences",
    );
    q.snap("40-delete-all-status");
    q.undo_click();
    q.check(
        q.panel.events.get("mock-standup-w1-tue").is_some()
            && q.panel.events.get("mock-standup-w2").is_some()
            && q.panel.events.get("mock-standup-w3").is_some(),
        "undo restores all deleted occurrences",
    );
    q.snap("41-delete-all-undo");

    // 42 keyboard selection, arrows, Shift+F10 menu, Enter edit
    q.panel.mouse = None;
    q.hover((400.0, 300.0));
    q.panel.mouse = None;
    q.build();
    q.key(0x09);
    q.check(q.panel.week_ui.sel.is_some(), "Tab selects first event");
    q.snap("42-keyboard-selection");
    let first = q.panel.week_ui.sel.clone().unwrap();
    q.key(0x27);
    q.check(q.panel.week_ui.sel.as_ref() != Some(&first), "Right moves selection");
    q.snap("43-keyboard-moved");
    q.panel.week_ui.sel = Some("mock-product-sync".into());
    let opened = week_actions::context_menu(&mut q.panel, None);
    q.check(opened && q.panel.week_ui.menu.is_some(), "keyboard context menu opens on selection");
    q.snap("44-keyboard-menu");
    q.key(0x1b);
    q.check(q.panel.week_ui.menu.is_none() && q.panel.week_ui.sel.is_some(), "Esc closes keyboard menu, keeps selection");
    q.key(0x1b);
    q.check(q.panel.week_ui.sel.is_none(), "next Esc clears selection");
    q.snap("45-keyboard-selection-cleared");

    // 46 Esc cancels active drag
    let sync_c = q.center("mock-product-sync");
    q.press(sync_c);
    let mid = (sync_c.0 - 60.0, sync_c.1 - 120.0);
    q.move_to(mid);
    q.check(q.panel.week_overlay.is_some(), "overlay during drag before Esc");
    q.snap("46-drag-before-esc");
    q.key(0x1b);
    q.check(q.panel.week_overlay.is_none() && !q.drag.active(), "Esc cancels active drag");
    q.check(
        q.ev("mock-product-sync").start == 960,
        "cancelled drag leaves event unchanged",
    );
    q.snap("47-drag-cancelled");

    // 48 week navigation + worst-case day
    let today_btn = q.header_center("Today");
    q.click(today_btn);
    let next = q.header_center("Next");
    q.click(next);
    q.check(
        q.panel.day == mock::today() + 7,
        &format!("Next moves to next week (day+{})", q.panel.day - mock::today()),
    );
    q.panel.mouse = None;
    q.panel.week_scroll = 190.0;
    q.snap("48-next-week-worst-case");
    q.check(
        q.panel.week_boxes.iter().any(|b| b.id == "mock-worst-1"),
        "worst-case Thursday events rendered",
    );
    let prev = q.header_center("Prev");
    q.click(prev);
    q.click(prev);
    q.check(
        q.panel.day == mock::today() - 7,
        &format!("Prev moves back a week (day+{})", q.panel.day - mock::today()),
    );
    q.snap("49-prev-week");
    let today_btn = q.header_center("Today");
    q.click(today_btn);
    q.check(q.panel.day == mock::today(), "Today returns to mock today");
    q.panel.week_scroll = ui::week::DEFAULT_SCROLL;
    q.snap("50-today");

    // 51 Day <-> Week tabs
    let day_tab = q.header_center("Day");
    q.click(day_tab);
    q.check(q.panel.mode == ViewMode::Day, "Day tab switches to day view");
    q.snap("51-day-tab");
    let week_tab = q.header_center("Week");
    q.click(week_tab);
    q.check(q.panel.mode == ViewMode::Week, "Week tab switches back");
    q.panel.week_scroll = ui::week::DEFAULT_SCROLL;
    q.snap("52-week-tab");

    // 53 wheel scroll clamp
    q.panel.scroll_week(10000.0);
    q.build();
    let max = q.panel.week_scroll;
    q.check(max > 0.0, "week scroll moves");
    q.snap("53-scrolled-bottom");
    q.panel.scroll_week(-10000.0);
    q.build();
    q.check(q.panel.week_scroll == 0.0, "week scroll clamps at top");
    q.snap("54-scrolled-top");
    q.panel.week_scroll = ui::week::DEFAULT_SCROLL;

    // 55 single undo history across operations
    let sync_c = q.center("mock-product-sync");
    q.press(sync_c);
    q.release(sync_c);
    q.key(0x2e); // delete
    q.undo_click(); // undo delete
    q.check(q.panel.events.get("mock-product-sync").is_some(), "undo after delete restores");
    q.check(q.panel.week_ui.undo.is_none(), "undo history consumed after one undo");
    q.snap("55-single-undo-history");

    // 56 hover resize bar visuals close-up for a short event
    let files = q.center("mock-final-files");
    q.hover(files);
    q.snap("56-hover-short-event");

    println!("---");
    if q.fails.is_empty() {
        println!("ALL CHECKS PASSED");
    } else {
        println!("{} CHECKS FAILED:", q.fails.len());
        for f in &q.fails {
            println!("  {f}");
        }
        std::process::exit(1);
    }
}
