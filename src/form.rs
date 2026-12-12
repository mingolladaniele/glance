use serde_json::{json, Map, Value};

use crate::data::{day_label, duration, hm, rfc3339_local, weekday, ymd, CalInfo, Event};
use crate::google::{and_list, WriteErr};
use crate::sync::EventWrite;
use crate::ui::{
    rect, rgb, white, Color, Font, Gfx, Ic, Prim, Rf, HOVER, NOW, PRESS, STROKE, TEXT, TEXT2,
    TEXT3, TEXT4,
};

pub const FORM_W: f32 = 340.0;
const ROW_R: f32 = 336.0;
const VAL_X: f32 = 79.0;
const NOTES_MAX_H: f32 = 144.0;
const DAY_MIN: u32 = 1440;
const TIME_ERR: &str = "Not a valid time. Use 24-hour time, like 9:00 or 1930.";
const DUR_ERR: &str = "Not a valid duration. Use minutes (45) or hours (1h30).";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    New,
    Edit,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Idle,
    Saving,
    Deleting,
    Failed(WriteErr, bool),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Title,
    Day,
    Start,
    End,
    Duration,
    AllDay,
    Calendar,
    Where,
    Notes,
    Link,
    Delete,
    Keep,
    ConfirmDelete,
    Cancel,
    Save,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FHit {
    Field(Field),
    Dec(Field),
    Inc(Field),
    Cal(usize),
}

#[derive(Debug, PartialEq)]
pub enum Act {
    None,
    Redraw,
    Close,
    Save,
    Delete,
    Open(String),
}

pub struct Other {
    pub id: Option<String>,
    pub idx: usize,
    pub start: u32,
    pub end: u32,
    pub title: String,
    pub all_day: bool,
}

pub struct Form {
    pub mode: Mode,
    pub id: Option<String>,
    pub src: Option<usize>,
    pub orig_cal: Option<String>,
    pub cal: String,
    pub color: u32,
    pub title: String,
    pub place: String,
    pub notes: String,
    orig_place: String,
    orig_notes: String,
    pub all_day: bool,
    pub day: i32,
    pub start: u32,
    pub end: u32,
    pub days: i32,
    pub recurring: Option<String>,
    pub rule: Option<String>,
    pub organizer: Option<(String, usize)>,
    pub cal_locked: Option<String>,
    pub link: Option<String>,
    pub tz: Option<String>,
    pub cal_open: bool,
    pub confirm: bool,
    pub status: Status,
    pub dirty: bool,
    pub focus: Field,
    pub buf: String,
    pub time_sel: bool,
    pub time_err: Option<String>,
    pub seq: u64,
    pub calendars: Vec<CalInfo>,
    pub prims: Vec<Prim>,
    pub hits: Vec<(Rf, FHit)>,
    pub height: f32,
}

pub fn parse_time(s: &str) -> Option<u32> {
    let s = s.trim();
    let (h, m) = match s.find([':', '.']) {
        Some(i) => (&s[..i], &s[i + 1..]),
        None if s.len() > 2 => s.split_at(s.len() - 2),
        None => (s, "0"),
    };
    if h.is_empty() || h.len() > 2 || m.is_empty() || m.len() > 2 {
        return None;
    }
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub fn parse_duration(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(i) = s.find(['h', 'H']) {
        let h: u32 = s[..i].parse().ok()?;
        let rest = &s[i + 1..];
        let m: u32 = if rest.is_empty() {
            0
        } else {
            rest.parse().ok()?
        };
        return (m < 60).then_some(h * 60 + m);
    }
    if let Some(i) = s.find([':', '.']) {
        let h: u32 = s[..i].parse().ok()?;
        let m: u32 = s[i + 1..].parse().ok()?;
        return (m < 60).then_some(h * 60 + m);
    }
    s.parse().ok()
}

pub fn next_free(day: i32, today: i32, now: u32, events: &[Other]) -> u32 {
    let mut t = if day == today {
        (now + 1).div_ceil(30) * 30
    } else {
        9 * 60
    };
    for _ in 0..48 {
        if t + 30 > DAY_MIN {
            break;
        }
        if !events
            .iter()
            .any(|e| !e.all_day && e.start < t + 30 && t < e.end)
        {
            return t;
        }
        t += 30;
    }
    t.min(DAY_MIN - 30)
}

fn snap(cur: u32, dir: i32) -> u32 {
    if dir > 0 {
        cur / 15 * 15 + 15
    } else {
        (cur.div_ceil(15) * 15).saturating_sub(15)
    }
}

fn default_cal(cals: &[CalInfo]) -> Option<&CalInfo> {
    cals.iter()
        .find(|c| c.primary && c.writable)
        .or_else(|| cals.iter().find(|c| c.writable))
        .or_else(|| cals.first())
}

impl Form {
    fn blank(mode: Mode, day: i32, seq: u64, calendars: Vec<CalInfo>) -> Self {
        let (cal, color) = default_cal(&calendars).map_or(("primary".to_string(), 0x039be5), |c| {
            (c.id.clone(), c.color)
        });
        Form {
            mode,
            id: None,
            src: None,
            orig_cal: None,
            cal,
            color,
            title: String::new(),
            place: String::new(),
            notes: String::new(),
            orig_place: String::new(),
            orig_notes: String::new(),
            all_day: false,
            day,
            start: 9 * 60,
            end: 9 * 60 + 30,
            days: 1,
            recurring: None,
            rule: None,
            organizer: None,
            cal_locked: None,
            link: None,
            tz: None,
            cal_open: false,
            confirm: false,
            status: Status::Idle,
            dirty: false,
            focus: Field::Title,
            buf: String::new(),
            time_sel: false,
            time_err: None,
            seq,
            calendars,
            prims: Vec::new(),
            hits: Vec::new(),
            height: 0.0,
        }
    }

    pub fn new_event(
        day: i32,
        today: i32,
        now: u32,
        events: &[Other],
        calendars: Vec<CalInfo>,
        seq: u64,
    ) -> Self {
        let mut f = Self::blank(Mode::New, day, seq, calendars);
        f.start = next_free(day, today, now, events);
        f.end = f.start + 30;
        f
    }

    pub fn edit(e: &Event, day: i32, idx: usize, calendars: Vec<CalInfo>, seq: u64) -> Self {
        let mut f = Self::blank(Mode::Edit, day, seq, calendars);
        f.src = Some(idx);
        f.title = e.title.clone();
        f.color = e.color;
        f.link = e.link.clone();
        f.all_day = e.all_day;
        match &e.meta {
            Some(m) => {
                f.id = Some(m.id.clone());
                f.cal = m.cal.clone();
                f.orig_cal = Some(m.cal.clone());
                f.day = m.from.0;
                if e.all_day {
                    f.days = (m.to.0 - m.from.0).max(1);
                } else {
                    f.start = m.from.1;
                    f.end = ((m.to.0 - m.from.0).max(0) as u32 * DAY_MIN + m.to.1).max(m.from.1);
                }
                f.place = m.location.clone();
                f.notes = m.notes.clone();
                f.recurring = m.recurring.clone();
                f.organizer = m.organizer.clone().map(|o| (o, m.guests));
                f.tz = m.tz.clone();
                if let Some(c) = f.calendars.iter().find(|c| c.id == m.cal) {
                    if !c.writable {
                        f.cal_locked = Some(c.name.clone());
                    }
                }
            }
            None => {
                if !e.all_day {
                    f.start = e.start;
                    f.end = e.end;
                }
            }
        }
        f.orig_place = f.place.clone();
        f.orig_notes = f.notes.clone();
        f.focus = if f.locked() {
            Field::Cancel
        } else {
            Field::Title
        };
        f
    }

    pub fn locked(&self) -> bool {
        self.organizer.is_some() || self.cal_locked.is_some()
    }

    pub fn busy(&self) -> bool {
        matches!(self.status, Status::Saving | Status::Deleting)
    }

    pub fn end_bad(&self) -> bool {
        !self.all_day && self.end <= self.start
    }

    fn cal_fixed(&self) -> bool {
        self.mode == Mode::Edit && self.recurring.is_some()
    }

    pub fn can_save(&self) -> bool {
        !self.locked()
            && !self.busy()
            && !self.title.trim().is_empty()
            && !self.end_bad()
            && (self.mode == Mode::New || self.dirty)
    }

    fn touched(&mut self) {
        self.dirty = true;
        if let Status::Failed(..) = self.status {
            self.status = Status::Idle;
        }
    }

    pub fn set_start(&mut self, v: u32) {
        let len = self.end.saturating_sub(self.start).max(15);
        self.start = v.min(DAY_MIN - 1);
        self.end = self.start + len;
        self.touched();
    }

    pub fn set_end(&mut self, v: u32) {
        self.end = v.min(DAY_MIN * 7);
        self.touched();
    }

    pub fn step(&mut self, field: Field, dir: i32) {
        if self.locked() || self.busy() {
            return;
        }
        self.commit_buf();
        match field {
            Field::Day => {
                self.day += dir;
                self.touched();
            }
            Field::Start => self.set_start(snap(self.start, dir)),
            Field::End => self.set_end(snap(self.end, dir)),
            _ => return,
        }
        self.load_buf();
    }

    pub fn toggle_all_day(&mut self) {
        self.all_day = !self.all_day;
        self.days = self.days.max(1);
        self.touched();
    }

    fn typed_end(&self, v: u32) -> u32 {
        if v == 0 || (v <= self.start && self.end >= DAY_MIN) {
            v + DAY_MIN
        } else {
            v
        }
    }

    fn load_buf(&mut self) {
        self.buf = match self.focus {
            Field::Start => hm(self.start),
            Field::End => hm(self.end % DAY_MIN),
            Field::Duration => hm(self.end.saturating_sub(self.start)),
            _ => String::new(),
        };
        self.time_sel = matches!(self.focus, Field::Start | Field::End | Field::Duration);
    }

    fn commit_buf(&mut self) {
        match self.focus {
            Field::Start => match parse_time(&self.buf) {
                Some(v) => {
                    self.time_err = None;
                    if v != self.start {
                        self.set_start(v);
                    }
                }
                None => self.time_err = Some(TIME_ERR.into()),
            },
            Field::End => match parse_time(&self.buf) {
                Some(v) => {
                    self.time_err = None;
                    let e = self.typed_end(v);
                    if e != self.end {
                        self.set_end(e);
                    }
                }
                None => self.time_err = Some(TIME_ERR.into()),
            },
            Field::Duration => match parse_duration(&self.buf) {
                Some(d) if d > 0 => {
                    self.time_err = None;
                    let e = self.start + d;
                    if e != self.end {
                        self.set_end(e);
                    }
                }
                _ => self.time_err = Some(DUR_ERR.into()),
            },
            _ => {}
        }
        self.load_buf();
    }

    pub fn set_focus(&mut self, f: Field) {
        if self.focus != f {
            self.commit_buf();
            self.focus = f;
            self.load_buf();
        }
    }

    pub fn focusables(&self) -> Vec<Field> {
        let mut v = Vec::new();
        if !self.locked() {
            v.push(Field::Title);
            v.push(Field::Day);
            if !self.all_day {
                v.extend([Field::Start, Field::End, Field::Duration]);
            }
            v.push(Field::AllDay);
            if !self.cal_fixed() {
                v.push(Field::Calendar);
            }
            v.extend([Field::Where, Field::Notes]);
        }
        if self.mode == Mode::Edit {
            if self.confirm {
                v.extend([Field::Keep, Field::ConfirmDelete]);
            } else {
                v.push(Field::Link);
                if !self.locked() {
                    v.push(Field::Delete);
                }
            }
        }
        v.push(Field::Cancel);
        if self.can_save() {
            v.push(Field::Save);
        }
        v
    }

    pub fn tab(&mut self, back: bool) {
        let list = self.focusables();
        let i = list.iter().position(|f| *f == self.focus);
        let n = list.len() as i32;
        let next = match i {
            Some(i) => (i as i32 + if back { -1 } else { 1 }).rem_euclid(n),
            None => 0,
        };
        self.cal_open = false;
        self.set_focus(list[next as usize]);
    }

    fn text_field(&mut self) -> Option<&mut String> {
        if self.locked() || self.busy() {
            return None;
        }
        match self.focus {
            Field::Title => Some(&mut self.title),
            Field::Where => Some(&mut self.place),
            Field::Notes => Some(&mut self.notes),
            Field::Start | Field::End | Field::Duration => Some(&mut self.buf),
            _ => None,
        }
    }

    pub fn type_text(&mut self, s: &str) -> Act {
        let time = matches!(self.focus, Field::Start | Field::End);
        let dur = self.focus == Field::Duration;
        let notes = self.focus == Field::Notes;
        let replace = (time || dur) && self.time_sel;
        let Some(t) = self.text_field() else {
            return Act::None;
        };
        if replace {
            t.clear();
        }
        let mut digits = t.chars().filter(|c| c.is_ascii_digit()).count();
        for c in s.chars() {
            if time && !(c.is_ascii_digit() || c == ':' || c == '.') {
                continue;
            }
            if dur && !(c.is_ascii_digit() || c == ':' || c == '.' || c == 'h' || c == 'H') {
                continue;
            }
            if c == '\n' && !notes {
                continue;
            }
            if (time || dur) && c.is_ascii_digit() && digits >= 4 {
                continue;
            }
            if c.is_ascii_digit() {
                digits += 1;
            }
            t.push(c);
        }
        if replace {
            self.time_sel = false;
            self.time_err = None;
        }
        if !time && !dur {
            self.touched();
        }
        Act::Redraw
    }

    pub fn backspace(&mut self, word: bool) -> Act {
        let time = matches!(self.focus, Field::Start | Field::End | Field::Duration);
        let replace = time && self.time_sel;
        let Some(t) = self.text_field() else {
            return Act::None;
        };
        if replace {
            t.clear();
        } else if word {
            let keep = t.trim_end().rfind(char::is_whitespace).map_or(0, |i| i + 1);
            t.truncate(keep);
        } else {
            t.pop();
        }
        if replace {
            self.time_sel = false;
            self.time_err = None;
        }
        if !time {
            self.touched();
        }
        Act::Redraw
    }

    fn activate(&mut self, f: Field) -> Act {
        if self.busy() && f != Field::Cancel {
            return Act::None;
        }
        match f {
            Field::Cancel => Act::Close,
            Field::Save => {
                self.commit_buf();
                if self.can_save() {
                    Act::Save
                } else {
                    Act::Redraw
                }
            }
            Field::Link => self.link.clone().map_or(Act::None, Act::Open),
            Field::Delete => {
                self.confirm = true;
                self.focus = Field::Keep;
                Act::Redraw
            }
            Field::Keep => {
                self.confirm = false;
                self.focus = Field::Delete;
                Act::Redraw
            }
            Field::ConfirmDelete => Act::Delete,
            Field::AllDay => {
                self.toggle_all_day();
                Act::Redraw
            }
            Field::Calendar => {
                self.cal_open = !self.cal_open;
                Act::Redraw
            }
            _ => Act::None,
        }
    }

    pub fn space(&mut self) -> Act {
        match self.focus {
            Field::Title | Field::Where | Field::Notes => self.type_text(" "),
            Field::Start | Field::End | Field::Duration | Field::Day => Act::None,
            f => self.activate(f),
        }
    }

    pub fn enter(&mut self, ctrl: bool) -> Act {
        match self.focus {
            Field::Notes if !ctrl => self.type_text("\n"),
            Field::Calendar if self.cal_open => {
                self.cal_open = false;
                Act::Redraw
            }
            f @ (Field::Cancel
            | Field::Save
            | Field::Link
            | Field::Delete
            | Field::Keep
            | Field::ConfirmDelete
            | Field::Calendar) => self.activate(f),
            _ => self.activate(Field::Save),
        }
    }

    pub fn escape(&mut self) -> Act {
        if matches!(self.focus, Field::Start | Field::End | Field::Duration) {
            let committed = match self.focus {
                Field::Start => hm(self.start),
                Field::End => hm(self.end % DAY_MIN),
                _ => hm(self.end.saturating_sub(self.start)),
            };
            if self.buf != committed {
                self.time_err = None;
                self.load_buf();
                return Act::Redraw;
            }
        }
        if self.confirm {
            self.confirm = false;
            self.focus = Field::Delete;
            Act::Redraw
        } else if self.cal_open {
            self.cal_open = false;
            Act::Redraw
        } else {
            Act::Close
        }
    }

    fn choices(&self) -> Vec<usize> {
        (0..self.calendars.len())
            .filter(|&i| self.calendars[i].writable || self.calendars[i].id == self.cal)
            .collect()
    }

    pub fn pick_cal(&mut self, i: usize) {
        if let Some(c) = self.calendars.get(i) {
            if c.id != self.cal {
                self.cal = c.id.clone();
                self.color = c.color;
                self.touched();
            }
        }
        self.cal_open = false;
    }

    pub fn arrow(&mut self, dir: i32, vertical: bool) -> Act {
        match self.focus {
            Field::Day => self.step(Field::Day, dir),
            Field::Start | Field::End if vertical => self.step(self.focus, dir),
            Field::Start | Field::End | Field::Duration => {
                self.commit_buf();
            }
            Field::Calendar if vertical => {
                let list = self.choices();
                if let Some(p) = list.iter().position(|&i| self.calendars[i].id == self.cal) {
                    let n = (p as i32 - dir).clamp(0, list.len() as i32 - 1) as usize;
                    let open = self.cal_open;
                    self.pick_cal(list[n]);
                    self.cal_open = open;
                }
            }
            _ => return Act::None,
        }
        Act::Redraw
    }

    pub fn click(&mut self, pos: (f32, f32)) -> Act {
        let Some(h) = self.hit_at(pos) else {
            return Act::None;
        };
        if self.busy() && h != FHit::Field(Field::Cancel) {
            return Act::None;
        }
        match h {
            FHit::Dec(f) => self.step(f, -1),
            FHit::Inc(f) => self.step(f, 1),
            FHit::Cal(i) => self.pick_cal(i),
            FHit::Field(f) => {
                if !matches!(f, Field::Cancel | Field::Save | Field::Link) {
                    self.set_focus(f);
                }
                if !matches!(f, Field::Calendar) {
                    self.cal_open = false;
                }
                return match self.activate(f) {
                    Act::None => Act::Redraw,
                    a => a,
                };
            }
        }
        Act::Redraw
    }

    pub fn wheel(&mut self, pos: (f32, f32), dir: i32) -> Act {
        match self.hit_at(pos) {
            Some(FHit::Field(f @ (Field::Day | Field::Start | Field::End)))
            | Some(FHit::Dec(f))
            | Some(FHit::Inc(f)) => {
                self.step(f, dir);
                Act::Redraw
            }
            _ => Act::None,
        }
    }

    pub fn hit_at(&self, (x, y): (f32, f32)) -> Option<FHit> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
            .map(|(_, h)| *h)
    }

    pub fn overlaps(&self, others: &[Other]) -> Vec<String> {
        if self.all_day || self.end_bad() {
            return Vec::new();
        }
        let end = self.end.min(DAY_MIN);
        others
            .iter()
            .filter(|o| match (&self.id, &o.id) {
                (Some(a), Some(b)) => a != b,
                _ => self.mode == Mode::New || self.src != Some(o.idx),
            })
            .filter(|o| !o.all_day && o.start < end && self.start < o.end)
            .map(|o| o.title.clone())
            .collect()
    }

    pub fn error_sentence(&self) -> Option<String> {
        let Status::Failed(e, delete) = self.status else {
            return None;
        };
        let (not, verb) = if delete {
            ("Not deleted.", "Delete")
        } else {
            ("Not saved.", "Save")
        };
        Some(match e {
            WriteErr::Offline => format!("{not} You are offline: connect and press {verb} again."),
            WriteErr::Scope => format!(
                "{not} Glance can only read your calendar. Right click the tray icon, choose Reconnect Google and allow changes."
            ),
            WriteErr::Reconnect => format!(
                "{not} Google access expired. Right click the tray icon and choose Reconnect Google."
            ),
            WriteErr::Api => {
                format!("{not} Google Calendar did not accept it: press {verb} to try again.")
            }
        })
    }

    pub fn notes_sentences(&self) -> Vec<String> {
        let mut v = Vec::new();
        if self.recurring.is_some() {
            let day = weekday(self.day);
            v.push(match &self.rule {
                Some(r) => format!("Repeats {r}. Changes here apply to {day} only."),
                None => format!("This event repeats. Changes here apply to {day} only."),
            });
        }
        if let Some((who, n)) = &self.organizer {
            let g = if *n == 1 { "guest" } else { "guests" };
            v.push(format!(
                "{who} organises this event with {n} {g}, so only they can move it."
            ));
        } else if let Some(name) = &self.cal_locked {
            v.push(format!(
                "{name} is read-only, so Glance cannot change this event."
            ));
        }
        v
    }

    pub fn confirm_question(&self) -> String {
        if self.recurring.is_some() {
            format!(
                "Delete {} on {} only?",
                self.title.trim(),
                weekday(self.day)
            )
        } else {
            format!("Delete {}?", self.title.trim())
        }
    }

    fn end_aux(&self) -> String {
        if self.end_bad() {
            return "Ends before it starts".into();
        }
        match self.end.saturating_sub(1) / DAY_MIN {
            0 => String::new(),
            1 => "next day".into(),
            n => format!("+{n} days"),
        }
    }

    pub fn body(&self, offset: &dyn Fn(i32, u32) -> i32) -> Value {
        let edit = self.mode == Mode::Edit;
        let time = |day: i32, minute: u32, all_day: bool| -> Value {
            let mut m = Map::new();
            if all_day {
                m.insert("date".into(), json!(ymd(day)));
                if edit {
                    m.insert("dateTime".into(), Value::Null);
                }
            } else {
                let (d, mi) = (day + (minute / DAY_MIN) as i32, minute % DAY_MIN);
                m.insert(
                    "dateTime".into(),
                    json!(rfc3339_local(d, mi, offset(d, mi))),
                );
                if edit {
                    m.insert("date".into(), Value::Null);
                }
                if let Some(tz) = &self.tz {
                    m.insert("timeZone".into(), json!(tz));
                }
            }
            Value::Object(m)
        };
        let (start, end) = if self.all_day {
            (
                time(self.day, 0, true),
                time(self.day + self.days.max(1), 0, true),
            )
        } else {
            (
                time(self.day, self.start, false),
                time(self.day, self.end, false),
            )
        };
        let mut b = Map::new();
        b.insert("summary".into(), json!(self.title.trim()));
        b.insert("start".into(), start);
        b.insert("end".into(), end);
        if (!edit && !self.place.trim().is_empty()) || (edit && self.place != self.orig_place) {
            b.insert("location".into(), json!(self.place.trim()));
        }
        if (!edit && !self.notes.trim().is_empty()) || (edit && self.notes != self.orig_notes) {
            b.insert("description".into(), json!(self.notes.trim()));
        }
        Value::Object(b)
    }

    pub fn write(&self, offset: &dyn Fn(i32, u32) -> i32) -> EventWrite {
        EventWrite {
            seq: self.seq,
            id: self.id.clone(),
            cal: self.cal.clone(),
            from_cal: self.orig_cal.clone(),
            body: self.body(offset),
        }
    }

    pub fn as_event(&self) -> Event {
        Event {
            start: if self.all_day { 0 } else { self.start },
            end: if self.all_day {
                DAY_MIN
            } else {
                self.end.min(DAY_MIN)
            },
            title: self.title.trim().to_string(),
            color: self.color,
            meet: None,
            link: None,
            all_day: self.all_day,
            meta: None,
        }
    }

    fn cal_name(&self) -> String {
        self.calendars
            .iter()
            .find(|c| c.id == self.cal)
            .map_or_else(|| "Primary".into(), |c| c.name.clone())
    }
}

fn inside(r: &Rf, (x, y): (f32, f32)) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn tail_fit(gfx: &Gfx, f: Font, s: &str, w: f32) -> String {
    let mut t = s;
    while !t.is_empty() && gfx.measure(f, t) > w {
        let mut c = t.chars();
        c.next();
        t = c.as_str();
    }
    t.to_string()
}

fn fit_lines(gfx: &Gfx, s: &str, w: f32, from_end: bool) -> String {
    if gfx.para_height(Font::Body, s, w) <= NOTES_MAX_H {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    let cut = |n: usize| -> String {
        if from_end {
            format!("…{}", chars[chars.len() - n..].iter().collect::<String>())
        } else {
            format!("{}…", chars[..n].iter().collect::<String>().trim_end())
        }
    };
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if gfx.para_height(Font::Body, &cut(mid), w) <= NOTES_MAX_H {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    cut(lo)
}

struct Kit<'a> {
    gfx: &'a Gfx,
    mouse: Option<(f32, f32)>,
    focus: Field,
    prims: Vec<Prim>,
    hits: Vec<(Rf, FHit)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Btn {
    Plain,
    Primary,
    Danger,
}

impl Kit<'_> {
    fn hov(&self, r: &Rf) -> bool {
        self.mouse.is_some_and(|m| inside(r, m))
    }

    fn text(&mut self, r: Rf, s: impl Into<String>, f: Font, c: Color) {
        self.prims.push(Prim::Text {
            r,
            s: s.into(),
            f,
            c,
            right: false,
            strike: false,
        });
    }

    fn text_right(&mut self, r: Rf, s: impl Into<String>, f: Font, c: Color) {
        self.prims.push(Prim::Text {
            r,
            s: s.into(),
            f,
            c,
            right: true,
            strike: false,
        });
    }

    fn ring(&mut self, r: Rf, f: Field) {
        if self.focus == f {
            self.prims.push(Prim::Stroke(r, 4.0, white(0.6)));
        }
    }

    fn button(&mut self, right: f32, y: f32, label: &str, f: Field, kind: Btn, on: bool) -> f32 {
        let font = if kind == Btn::Plain {
            Font::Small
        } else {
            Font::SmallBold
        };
        let w = self.gfx.measure(font, label) + 16.0;
        let r = rect(right - w, y, right, y + 28.0);
        let hov = on && self.hov(&r);
        let color = match (kind, on) {
            (_, false) => TEXT4,
            (Btn::Danger, _) => rgb(NOW, 1.0),
            (Btn::Primary, _) => TEXT,
            (Btn::Plain, _) => {
                if hov {
                    TEXT
                } else {
                    TEXT2
                }
            }
        };
        let bg = match kind {
            Btn::Primary if on => Some(if hov { white(0.14) } else { PRESS }),
            Btn::Danger if hov => Some(rgb(NOW, 0.12)),
            Btn::Plain if hov => Some(HOVER),
            _ => None,
        };
        if let Some(bg) = bg {
            self.prims.push(Prim::Fill(r, 4.0, bg));
        }
        self.text(rect(r.left + 8.0, y, r.right, y + 28.0), label, font, color);
        if on {
            self.ring(r, f);
            self.hits.push((r, FHit::Field(f)));
        }
        r.left
    }

    fn stepper(&mut self, y: f32, f: Field) {
        for (x, ic, h) in [
            (276.0, Ic::Prev, FHit::Dec(f)),
            (304.0, Ic::Next, FHit::Inc(f)),
        ] {
            let r = rect(x, y + 2.0, x + 28.0, y + 30.0);
            let on = self.hov(&r);
            if on {
                self.prims.push(Prim::Fill(r, 4.0, HOVER));
            }
            self.prims.push(Prim::Icon(
                ic,
                x + 7.0,
                y + 9.0,
                if on { TEXT } else { TEXT3 },
            ));
            self.hits.push((r, h));
        }
    }

    fn row_bg(&mut self, r: Rf, f: Field, typing: bool, hit: bool) {
        if self.focus == f && typing {
            self.prims.push(Prim::Fill(r, 4.0, rgb(0x1e1e1e, 0.7)));
            self.prims.push(Prim::Fill(
                rect(r.left, r.bottom - 2.0, r.right, r.bottom),
                0.0,
                rgb(crate::ui::ACCENT, 1.0),
            ));
        } else if hit && self.hov(&r) {
            self.prims.push(Prim::Fill(r, 4.0, HOVER));
        }
        if hit && self.focus == f && !typing {
            self.ring(r, f);
        }
        if hit {
            self.hits.push((r, FHit::Field(f)));
        }
    }

    fn caret(&mut self, x: f32, y: f32) {
        self.prims
            .push(Prim::Fill(rect(x, y + 7.0, x + 1.0, y + 25.0), 0.0, TEXT));
    }

    fn para(&mut self, y: &mut f32, x: f32, s: &str, c: Color) {
        let w = 324.0 - x;
        let h = self.gfx.para_height(Font::Sub, s, w);
        self.prims.push(Prim::Para(
            rect(x, *y, 324.0, *y + h),
            s.to_string(),
            Font::Sub,
            c,
        ));
        *y += h;
    }
}

impl Form {
    pub fn build(&mut self, gfx: &Gfx, mouse: Option<(f32, f32)>, others: &[Other]) {
        let locked = self.locked();
        let busy = self.busy();
        let mut k = Kit {
            gfx,
            mouse,
            focus: self.focus,
            prims: Vec::new(),
            hits: Vec::new(),
        };
        let head = match (self.mode, locked) {
            (Mode::New, _) => "New event",
            (Mode::Edit, true) => "Event",
            (Mode::Edit, false) => "Edit event",
        };
        k.text(rect(16.0, 0.0, 200.0, 42.0), head, Font::Day, TEXT);
        if locked {
            k.button(332.0, 7.0, "Close", Field::Cancel, Btn::Plain, true);
        } else {
            let label = if self.status == Status::Saving {
                "Saving"
            } else {
                "Save"
            };
            let l = k.button(
                332.0,
                7.0,
                label,
                Field::Save,
                Btn::Primary,
                self.can_save(),
            );
            k.button(l - 4.0, 7.0, "Cancel", Field::Cancel, Btn::Plain, true);
        }

        let mut y = 42.0;
        if let Some(err) = self.error_sentence() {
            k.para(&mut y, 16.0, &err, rgb(NOW, 1.0));
            y += 6.0;
        }
        let value_c = if busy { TEXT3 } else { TEXT };
        let static_c = TEXT2;

        let title_r = rect(4.0, y, ROW_R, y + 40.0);
        let typing = !locked && !busy;
        k.row_bg(title_r, Field::Title, typing, typing);
        k.prims.push(Prim::Fill(
            rect(66.0, y + 11.0, 69.0, y + 29.0),
            1.5,
            rgb(self.color, 1.0),
        ));
        if self.title.is_empty() && !locked {
            k.text(rect(VAL_X, y, 330.0, y + 40.0), "Title", Font::Body, TEXT3);
        }
        let shown = if self.focus == Field::Title && typing {
            tail_fit(gfx, Font::Body, &self.title, 330.0 - VAL_X - 4.0)
        } else {
            self.title.clone()
        };
        k.text(
            rect(VAL_X, y, 330.0, y + 40.0),
            shown.clone(),
            Font::Body,
            value_c,
        );
        if self.focus == Field::Title && typing {
            k.caret(VAL_X + gfx.measure(Font::Body, &shown), y + 4.0);
        }
        y += 40.0;

        let sentences = self.notes_sentences();
        if !sentences.is_empty() {
            y += 2.0;
            for s in &sentences {
                k.para(&mut y, VAL_X, s, TEXT3);
                y += 6.0;
            }
        }

        let label = |k: &mut Kit, y: f32, s: &str| {
            k.text(rect(16.0, y, VAL_X, y + 32.0), s, Font::Small, TEXT3);
        };

        let r = rect(4.0, y, ROW_R, y + 32.0);
        k.row_bg(r, Field::Day, false, !locked);
        label(&mut k, y, "Day");
        k.text(
            rect(VAL_X, y, 270.0, y + 32.0),
            day_label(self.day),
            Font::Body,
            if locked { static_c } else { value_c },
        );
        if !locked {
            k.stepper(y, Field::Day);
        }
        y += 32.0;

        if !self.all_day {
            for (f, name) in [(Field::Start, "Starts"), (Field::End, "Ends")] {
                let r = rect(4.0, y, ROW_R, y + 32.0);
                let editing = typing && self.focus == f;
                k.row_bg(r, f, editing, !locked);
                label(&mut k, y, name);
                let v = if f == Field::Start {
                    self.start
                } else {
                    self.end % DAY_MIN
                };
                let s = if editing { self.buf.clone() } else { hm(v) };
                let bad = f == Field::End && self.end_bad();
                let c = if bad {
                    rgb(NOW, 1.0)
                } else if locked {
                    static_c
                } else {
                    value_c
                };
                k.text(
                    rect(VAL_X, y, VAL_X + 60.0, y + 32.0),
                    s.clone(),
                    Font::Body,
                    c,
                );
                if editing {
                    let tw = gfx.measure(Font::Body, &s);
                    if self.time_sel {
                        k.prims.push(Prim::Fill(
                            rect(VAL_X, y + 6.0, VAL_X + tw + 2.0, y + 26.0),
                            2.0,
                            white(0.24),
                        ));
                    }
                    k.caret(VAL_X + tw, y);
                }
                if f == Field::End {
                    k.text_right(
                        rect(140.0, y, if locked { 330.0 } else { 270.0 }, y + 32.0),
                        self.end_aux(),
                        Font::Small,
                        if bad { rgb(NOW, 1.0) } else { TEXT3 },
                    );
                }
                if !locked {
                    k.stepper(y, f);
                }
                y += 32.0;
            }
            {
                let r = rect(4.0, y, ROW_R, y + 32.0);
                let editing = typing && self.focus == Field::Duration;
                k.row_bg(r, Field::Duration, editing, !locked);
                label(&mut k, y, "Duration");
                let s = if editing {
                    self.buf.clone()
                } else {
                    duration(self.start, self.end)
                };
                let bad = self.end_bad();
                let c = if bad {
                    rgb(NOW, 1.0)
                } else if locked {
                    static_c
                } else {
                    value_c
                };
                k.text(rect(VAL_X, y, 200.0, y + 32.0), s.clone(), Font::Body, c);
                if editing {
                    let tw = gfx.measure(Font::Body, &s);
                    if self.time_sel {
                        k.prims.push(Prim::Fill(
                            rect(VAL_X, y + 6.0, VAL_X + tw + 2.0, y + 26.0),
                            2.0,
                            white(0.24),
                        ));
                    }
                    k.caret(VAL_X + tw, y);
                }
                y += 32.0;
            }
            if let Some(err) = &self.time_err {
                y += 2.0;
                k.para(&mut y, VAL_X, err, rgb(NOW, 1.0));
                y += 6.0;
            }
            let ov = self.overlaps(others);
            if !ov.is_empty() {
                y += 2.0;
                k.para(
                    &mut y,
                    VAL_X,
                    &format!("Overlaps {}.", and_list(&ov)),
                    TEXT3,
                );
                y += 6.0;
            }
        }

        if !locked {
            let r = rect(4.0, y, ROW_R, y + 32.0);
            k.row_bg(r, Field::AllDay, false, !busy);
            label(&mut k, y, "All day");
            let sw = rect(VAL_X, y + 7.0, VAL_X + 36.0, y + 25.0);
            if self.all_day {
                k.prims.push(Prim::Fill(sw, 9.0, TEXT2));
                k.prims.push(Prim::Circle(
                    VAL_X + 26.0,
                    y + 16.0,
                    5.0,
                    Some(rgb(0x2b2b2b, 1.0)),
                    None,
                ));
            } else {
                k.prims.push(Prim::Stroke(sw, 9.0, TEXT3));
                k.prims
                    .push(Prim::Circle(VAL_X + 8.0, y + 16.0, 5.0, Some(TEXT2), None));
            }
            y += 32.0;
        }

        let fixed = locked || self.cal_fixed();
        let r = rect(4.0, y, ROW_R, y + 32.0);
        k.row_bg(r, Field::Calendar, false, !fixed && !busy);
        label(&mut k, y, "Calendar");
        k.text(
            rect(VAL_X, y, 300.0, y + 32.0),
            self.cal_name(),
            Font::Body,
            if fixed { static_c } else { value_c },
        );
        if !fixed {
            k.prims.push(Prim::Icon(Ic::Down, 312.0, y + 9.0, TEXT3));
        }
        y += 32.0;
        if self.cal_open && !fixed {
            for i in self.choices() {
                let c = &self.calendars[i];
                let r = rect(4.0, y, ROW_R, y + 28.0);
                if k.hov(&r) {
                    k.prims.push(Prim::Fill(r, 4.0, HOVER));
                }
                k.prims.push(Prim::Fill(
                    rect(VAL_X, y + 7.0, VAL_X + 3.0, y + 21.0),
                    1.5,
                    rgb(c.color, 1.0),
                ));
                k.text(
                    rect(92.0, y, 300.0, y + 28.0),
                    c.name.clone(),
                    Font::Body,
                    TEXT,
                );
                if c.id == self.cal {
                    k.prims.push(Prim::Icon(Ic::Tick, 310.0, y + 7.0, TEXT2));
                }
                k.hits.push((r, FHit::Cal(i)));
                y += 28.0;
            }
        }

        if locked {
            if !self.place.is_empty() {
                label(&mut k, y, "Where");
                k.text(
                    rect(VAL_X, y, 330.0, y + 32.0),
                    self.place.clone(),
                    Font::Body,
                    static_c,
                );
                y += 32.0;
            }
        } else {
            let r = rect(4.0, y, ROW_R, y + 32.0);
            let editing = typing && self.focus == Field::Where;
            k.row_bg(r, Field::Where, editing, typing);
            label(&mut k, y, "Where");
            if self.place.is_empty() {
                k.text(
                    rect(VAL_X, y, 330.0, y + 32.0),
                    "Add a place",
                    Font::Body,
                    TEXT3,
                );
            }
            let shown = if editing {
                tail_fit(gfx, Font::Body, &self.place, 330.0 - VAL_X - 4.0)
            } else {
                self.place.clone()
            };
            k.text(
                rect(VAL_X, y, 330.0, y + 32.0),
                shown.clone(),
                Font::Body,
                value_c,
            );
            if editing {
                k.caret(VAL_X + gfx.measure(Font::Body, &shown), y);
            }
            y += 32.0;
        }

        if !locked || !self.notes.is_empty() {
            let editing = typing && self.focus == Field::Notes;
            let w = 330.0 - VAL_X;
            let shown = fit_lines(gfx, &self.notes, w, editing);
            let th = gfx.para_height(Font::Body, &shown, w).max(18.0);
            let r = rect(4.0, y, ROW_R, y + th + 14.0);
            k.row_bg(r, Field::Notes, editing, typing);
            k.text(rect(16.0, y, VAL_X, y + 32.0), "Notes", Font::Small, TEXT3);
            if self.notes.is_empty() && !locked {
                k.text(
                    rect(VAL_X, y, 330.0, y + 32.0),
                    "Add notes",
                    Font::Body,
                    TEXT3,
                );
            }
            k.prims.push(Prim::Para(
                rect(VAL_X, y + 7.0, 330.0, y + 7.0 + th),
                shown.clone(),
                Font::Body,
                if locked { static_c } else { value_c },
            ));
            if editing {
                let (cx, cy, ch) = gfx.para_end(Font::Body, &shown, w);
                let ch = if ch > 0.0 { ch } else { 18.0 };
                k.prims.push(Prim::Fill(
                    rect(
                        VAL_X + cx,
                        y + 7.0 + cy,
                        VAL_X + cx + 1.0,
                        y + 7.0 + cy + ch,
                    ),
                    0.0,
                    TEXT,
                ));
            }
            y += th + 14.0;
        }

        if self.mode == Mode::Edit {
            y += 8.0;
            k.prims.push(Prim::Line(0.0, FORM_W, y, STROKE));
            y += 5.0;
            if self.confirm {
                k.prims.push(Prim::Fill(
                    rect(4.0, y, ROW_R, y + 36.0),
                    4.0,
                    rgb(NOW, 0.07),
                ));
                let deleting = self.status == Status::Deleting;
                let l = k.button(
                    332.0,
                    y + 4.0,
                    if deleting { "Deleting" } else { "Delete" },
                    Field::ConfirmDelete,
                    Btn::Danger,
                    !deleting,
                );
                let l = k.button(l, y + 4.0, "Keep", Field::Keep, Btn::Plain, !deleting);
                k.text(
                    rect(16.0, y, l - 8.0, y + 36.0),
                    self.confirm_question(),
                    Font::Sub,
                    TEXT,
                );
            } else {
                let tw = gfx.measure(Font::Small, "Open in Google Calendar");
                let r = rect(8.0, y + 4.0, 38.0 + tw + 8.0, y + 32.0);
                let on = self.link.is_some() && k.hov(&r);
                if on {
                    k.prims.push(Prim::Fill(r, 4.0, HOVER));
                }
                let c = if self.link.is_none() {
                    TEXT4
                } else if on {
                    TEXT
                } else {
                    TEXT3
                };
                k.prims.push(Prim::Icon(Ic::Open, 16.0, y + 11.0, c));
                k.text(
                    rect(38.0, y, r.right, y + 36.0),
                    "Open in Google Calendar",
                    Font::Small,
                    c,
                );
                if self.link.is_some() {
                    k.ring(r, Field::Link);
                    k.hits.push((r, FHit::Field(Field::Link)));
                }
                if !locked {
                    let w = gfx.measure(Font::Small, "Delete") + 16.0;
                    let r = rect(332.0 - w, y + 4.0, 332.0, y + 32.0);
                    let on = !busy && k.hov(&r);
                    if on {
                        k.prims.push(Prim::Fill(r, 4.0, HOVER));
                    }
                    k.text(
                        rect(r.left + 8.0, y, r.right, y + 36.0),
                        "Delete",
                        Font::Small,
                        if on { rgb(NOW, 1.0) } else { TEXT3 },
                    );
                    k.ring(r, Field::Delete);
                    k.hits.push((r, FHit::Field(Field::Delete)));
                }
            }
            y += 36.0;
        }
        y += 6.0;
        self.prims = k.prims;
        self.hits = k.hits;
        self.height = y.ceil();
        self.prims.push(Prim::Fill(
            rect(FORM_W - 1.0, 0.0, FORM_W, self.height),
            0.0,
            STROKE,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{days_from_civil, EventMeta};

    fn cals() -> Vec<CalInfo> {
        vec![
            CalInfo {
                id: "holidays".into(),
                name: "Holidays".into(),
                color: 1,
                writable: false,
                primary: false,
            },
            CalInfo {
                id: "me@x.com".into(),
                name: "Personal".into(),
                color: 2,
                writable: true,
                primary: true,
            },
            CalInfo {
                id: "work".into(),
                name: "Work".into(),
                color: 3,
                writable: true,
                primary: false,
            },
        ]
    }

    fn other(idx: usize, start: u32, end: u32, title: &str) -> Other {
        Other {
            id: Some(format!("e{idx}")),
            idx,
            start,
            end,
            title: title.into(),
            all_day: false,
        }
    }

    fn event(meta: Option<EventMeta>) -> Event {
        Event {
            start: 930,
            end: 960,
            title: "Dentist".into(),
            color: 9,
            meet: None,
            link: Some("https://calendar.google.com/x".into()),
            all_day: false,
            meta,
        }
    }

    fn meta(day: i32) -> EventMeta {
        EventMeta {
            id: "e1".into(),
            cal: "me@x.com".into(),
            from: (day, 930),
            to: (day, 960),
            location: "Carrer de Verdi 32".into(),
            ..Default::default()
        }
    }

    #[test]
    fn times_parse_like_the_prototype() {
        assert_eq!(parse_time("9"), Some(540));
        assert_eq!(parse_time("9:30"), Some(570));
        assert_eq!(parse_time("09.05"), Some(545));
        assert_eq!(parse_time("1530"), Some(930));
        assert_eq!(parse_time("24:00"), None);
        assert_eq!(parse_time("9:7"), Some(547));
        assert_eq!(parse_time("x"), None);
        assert_eq!(parse_time(""), None);
    }

    #[test]
    fn keypad_times_parse() {
        assert_eq!(parse_time("19"), Some(1140));
        assert_eq!(parse_time("9"), Some(540));
        assert_eq!(parse_time("1930"), Some(1170));
        assert_eq!(parse_time("19:30"), Some(1170));
        assert_eq!(parse_time("19.30"), Some(1170));
        assert_eq!(parse_time("00:00"), Some(0));
        assert_eq!(parse_time("25"), None);
        assert_eq!(parse_time("1960"), None);
        assert_eq!(parse_time("123"), Some(83));
        assert_eq!(
            parse_time("193"),
            None,
            "three digits read as 1:93, invalid"
        );
    }

    #[test]
    fn durations_parse() {
        assert_eq!(parse_duration("45"), Some(45));
        assert_eq!(parse_duration("1h"), Some(60));
        assert_eq!(parse_duration("1h30"), Some(90));
        assert_eq!(parse_duration("1:30"), Some(90));
        assert_eq!(parse_duration("1.30"), Some(90));
        assert_eq!(parse_duration("24:00"), Some(1440));
        assert_eq!(parse_duration("00:00"), Some(0));
        assert_eq!(parse_duration("1h60"), None);
        assert_eq!(parse_duration(""), None);
        assert_eq!(parse_duration("x"), None);
    }

    #[test]
    fn next_free_half_hour() {
        let evs = [other(0, 870, 960, "Call"), other(1, 960, 990, "Dentist")];
        assert_eq!(next_free(5, 5, 860, &[]), 870, "14:20 rounds up to 14:30");
        assert_eq!(next_free(5, 5, 860, &evs), 990);
        assert_eq!(next_free(5, 5, 870, &evs), 990);
        assert_eq!(next_free(5, 5, 600, &evs), 630);
        assert_eq!(next_free(6, 5, 860, &evs[..0]), 540);
        assert_eq!(next_free(5, 5, 1435, &[]), 1410);
        let f = Form::new_event(5, 5, 860, &evs, cals(), 1);
        assert_eq!((f.start, f.end, f.cal.as_str()), (990, 1020, "me@x.com"));
        assert_eq!(f.focus, Field::Title);
    }

    #[test]
    fn steppers_snap_to_quarter_hours_and_keep_length() {
        let mut f = Form::new_event(5, 5, 860, &[], cals(), 1);
        f.start = 907;
        f.end = 937;
        f.step(Field::Start, 1);
        assert_eq!((f.start, f.end), (915, 945));
        f.step(Field::Start, -1);
        assert_eq!((f.start, f.end), (900, 930));
        f.step(Field::End, -1);
        f.step(Field::End, -1);
        assert_eq!(f.end, 900);
        assert!(f.end_bad());
        f.step(Field::Day, -1);
        assert_eq!(f.day, 4);
        f.set_start(1430);
        assert_eq!(f.end, 1445, "a bad range keeps at least 15 minutes");
        assert_eq!(f.end_aux(), "next day");
        assert!(!f.end_bad());
    }

    #[test]
    fn validation_blocks_save() {
        let mut f = Form::new_event(5, 5, 860, &[], cals(), 1);
        assert!(!f.can_save(), "no title");
        f.type_text("Call the accountant");
        assert!(f.can_save());
        f.set_end(f.start);
        assert!(!f.can_save());
        assert_eq!(f.end_aux(), "Ends before it starts");
        f.toggle_all_day();
        assert!(f.can_save(), "all-day ignores the times");
        f.title = "   ".into();
        assert!(!f.can_save());
    }

    #[test]
    fn typing_a_time_commits_on_tab() {
        let mut f = Form::new_event(6, 5, 860, &[], cals(), 1);
        f.title = "x".into();
        f.set_focus(Field::Start);
        assert_eq!(f.buf, "9:00");
        for _ in 0..4 {
            f.backspace(false);
        }
        f.type_text("16:3ab0");
        f.tab(false);
        assert_eq!((f.start, f.end, f.focus), (990, 1020, Field::End));
        assert_eq!(f.buf, "17:00");
        f.buf = "0:00".into();
        f.tab(false);
        assert_eq!(f.end, 1440);
        assert_eq!(duration(f.start, f.end), "7 h 30");
    }

    #[test]
    fn typing_into_starts_replaces_and_commits() {
        let mut f = Form::new_event(6, 5, 860, &[], cals(), 1);
        assert_eq!(f.start, 540);
        f.set_focus(Field::Start);
        assert_eq!(f.buf, "9:00");
        assert!(f.time_sel, "the focused value is selected");
        f.type_text("19");
        assert_eq!(f.buf, "19", "the first keystroke replaced the value");
        f.tab(false);
        assert_eq!(f.start, 1140, "19 commits 19:00");
        assert_eq!(f.end, 1170, "the length is kept");
    }

    #[test]
    fn typed_times_cover_the_acid_cases() {
        for (input, expected) in [
            ("9", 540u32),
            ("1930", 1170),
            ("19:30", 1170),
            ("19.30", 1170),
        ] {
            let mut f = Form::new_event(6, 5, 860, &[], cals(), 1);
            f.set_focus(Field::Start);
            f.type_text(input);
            f.tab(false);
            assert_eq!(f.start, expected, "{input}");
        }
        let mut f = Form::new_event(6, 5, 860, &[], cals(), 1);
        f.set_focus(Field::Start);
        f.type_text("19305");
        f.tab(false);
        assert_eq!(f.start, 1170, "a fifth digit is ignored");
    }

    #[test]
    fn invalid_time_reverts_and_reports() {
        for input in ["25", "1960", "", "abc"] {
            let mut f = Form::new_event(6, 5, 860, &[], cals(), 1);
            let before = (f.start, f.end);
            f.set_focus(Field::Start);
            f.type_text(input);
            f.tab(false);
            assert_eq!((f.start, f.end), before, "{input:?} changes nothing");
            assert!(f.time_err.is_some(), "{input:?} reports an error");
        }
    }

    #[test]
    fn escape_reverts_a_typed_time() {
        let mut f = Form::new_event(6, 5, 860, &[], cals(), 1);
        f.set_focus(Field::Start);
        f.type_text("19");
        assert_eq!(f.escape(), Act::Redraw);
        assert_eq!(f.start, 540, "esc commits nothing");
        assert_eq!(f.buf, "9:00");
        assert_eq!(f.escape(), Act::Close, "a second esc closes the form");
    }

    #[test]
    fn typing_duration_moves_ends_and_keeps_starts() {
        for (input, expected) in [("45", 585u32), ("1h", 600), ("1h30", 630), ("1:30", 630)] {
            let mut f = Form::new_event(6, 5, 860, &[], cals(), 1);
            assert_eq!(f.start, 540);
            f.set_focus(Field::Duration);
            assert_eq!(f.buf, "0:30");
            f.type_text(input);
            f.tab(false);
            assert_eq!(f.start, 540, "{input} leaves starts alone");
            assert_eq!(f.end, expected, "{input}");
        }
    }

    #[test]
    fn edit_mode_and_dirty_tracking() {
        let d = days_from_civil(2026, 12, 11);
        let mut f = Form::edit(&event(Some(meta(d))), d, 3, cals(), 2);
        assert_eq!(f.mode, Mode::Edit);
        assert!(!f.can_save(), "nothing changed yet");
        assert_eq!(f.place, "Carrer de Verdi 32");
        f.type_text("!");
        assert!(f.can_save());
        let b = f.body(&|_, _| 60);
        assert_eq!(b["summary"], "Dentist!");
        assert!(b.get("location").is_none(), "unchanged fields are not sent");
        assert_eq!(b["start"]["dateTime"], "2026-12-11T15:30:00+01:00");
        assert_eq!(b["start"]["date"], Value::Null);
        let w = f.write(&|_, _| 60);
        assert_eq!(w.id.as_deref(), Some("e1"));
        assert_eq!(w.from_cal.as_deref(), Some("me@x.com"));
    }

    #[test]
    fn all_day_bodies() {
        let d = days_from_civil(2026, 12, 11);
        let mut f = Form::new_event(d, d, 600, &[], cals(), 1);
        f.title = "Q4 VAT".into();
        f.toggle_all_day();
        let b = f.body(&|_, _| 60);
        assert_eq!(b["start"], json!({"date": "2026-12-11"}));
        assert_eq!(b["end"], json!({"date": "2026-12-12"}));
        assert!(b.get("description").is_none());

        let mut m = meta(d);
        m.from = (d, 0);
        m.to = (d + 3, 0);
        let mut e = event(Some(m));
        e.all_day = true;
        let mut f = Form::edit(&e, d, 0, cals(), 1);
        assert_eq!(f.days, 3);
        f.step(Field::Day, 1);
        let b = f.body(&|_, _| 60);
        assert_eq!(b["start"]["date"], "2026-12-12");
        assert_eq!(b["end"]["date"], "2026-12-15");
        assert_eq!(b["end"]["dateTime"], Value::Null);
    }

    #[test]
    fn timezone_from_the_event_is_kept() {
        let d = days_from_civil(2026, 12, 11);
        let mut m = meta(d);
        m.tz = Some("Europe/Madrid".into());
        m.to = (d + 1, 30);
        let mut f = Form::edit(&event(Some(m)), d, 0, cals(), 1);
        assert_eq!(f.end, 1440 + 30);
        f.notes = "Bring the card".into();
        f.dirty = true;
        let b = f.body(&|_, _| 60);
        assert_eq!(b["end"]["dateTime"], "2026-12-12T00:30:00+01:00");
        assert_eq!(b["end"]["timeZone"], "Europe/Madrid");
        assert_eq!(b["description"], "Bring the card");
    }

    #[test]
    fn overlaps_name_the_other_events() {
        let d = 5;
        let evs = [
            other(0, 900, 960, "Customer call"),
            other(1, 930, 960, "Dentist"),
            other(2, 1140, 1200, "Running"),
        ];
        let mut f = Form::new_event(d, d, 600, &evs, cals(), 1);
        f.start = 900;
        f.end = 960;
        assert_eq!(f.overlaps(&evs), ["Customer call", "Dentist"]);
        let mut m = meta(d);
        m.from = (d, 930);
        let f = Form::edit(&event(Some(m)), d, 1, cals(), 1);
        assert_eq!(f.overlaps(&evs), ["Customer call"], "itself is left out");
        let f = Form::edit(&event(None), d, 1, cals(), 1);
        assert_eq!(
            f.overlaps(&evs),
            ["Customer call"],
            "sample events match by row"
        );
    }

    #[test]
    fn recurring_and_guest_locks() {
        let d = days_from_civil(2026, 12, 11);
        let mut m = meta(d);
        m.recurring = Some("abc".into());
        let mut f = Form::edit(&event(Some(m.clone())), d, 0, cals(), 1);
        assert_eq!(
            f.notes_sentences(),
            ["This event repeats. Changes here apply to Friday only."]
        );
        f.rule = Some("every weekday".into());
        assert_eq!(
            f.notes_sentences(),
            ["Repeats every weekday. Changes here apply to Friday only."]
        );
        assert!(!f.focusables().contains(&Field::Calendar));
        assert_eq!(f.confirm_question(), "Delete Dentist on Friday only?");

        m.recurring = None;
        m.organizer = Some("Alex Rivera".into());
        m.guests = 4;
        let f = Form::edit(&event(Some(m.clone())), d, 0, cals(), 1);
        assert!(f.locked() && !f.can_save());
        assert_eq!(
            f.notes_sentences(),
            ["Alex Rivera organises this event with 4 guests, so only they can move it."]
        );
        assert_eq!(f.focusables(), [Field::Link, Field::Cancel]);

        m.organizer = None;
        m.cal = "holidays".into();
        let f = Form::edit(&event(Some(m)), d, 0, cals(), 1);
        assert!(f.locked());
    }

    #[test]
    fn keyboard_flow() {
        let d = days_from_civil(2026, 12, 11);
        let mut f = Form::edit(&event(Some(meta(d))), d, 0, cals(), 1);
        assert_eq!(f.escape(), Act::Close);
        f.focus = Field::Delete;
        assert_eq!(f.enter(false), Act::Redraw);
        assert!(f.confirm);
        assert_eq!(f.focus, Field::Keep);
        assert_eq!(f.escape(), Act::Redraw);
        assert!(!f.confirm);
        f.focus = Field::Delete;
        f.enter(false);
        f.tab(false);
        assert_eq!(f.focus, Field::ConfirmDelete);
        assert_eq!(f.enter(false), Act::Delete);

        let mut f = Form::new_event(d, d, 600, &[], cals(), 1);
        assert_eq!(f.enter(false), Act::Redraw, "no title, no save");
        f.type_text("Lunch");
        assert_eq!(f.enter(false), Act::Save);
        f.focus = Field::Notes;
        f.enter(false);
        f.type_text("a");
        assert_eq!(f.notes, "\na");
        assert_eq!(f.enter(true), Act::Save);
        let n = f.focusables().len();
        for _ in 0..n {
            f.tab(false);
        }
        assert_eq!(f.focus, Field::Notes, "tab cycles inside the form");
        f.focus = Field::Calendar;
        f.arrow(1, true);
        assert_eq!(f.cal, "me@x.com", "top of the list");
        f.arrow(-1, true);
        assert_eq!(f.cal, "work");
        assert_eq!(f.color, 3);
    }

    #[test]
    fn failures_keep_the_entries_and_allow_retry() {
        let mut f = Form::new_event(5, 5, 600, &[], cals(), 1);
        f.type_text("Call");
        f.status = Status::Failed(WriteErr::Offline, false);
        assert_eq!(
            f.error_sentence().unwrap(),
            "Not saved. You are offline: connect and press Save again."
        );
        assert!(f.can_save());
        assert_eq!(f.title, "Call");
        f.status = Status::Failed(WriteErr::Reconnect, true);
        assert!(f.error_sentence().unwrap().starts_with("Not deleted."));
        f.type_text("s");
        assert_eq!(f.status, Status::Idle);
        f.status = Status::Saving;
        assert!(!f.can_save());
        assert_eq!(f.type_text("x"), Act::None);
    }
}
