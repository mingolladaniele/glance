use std::collections::HashMap;
use std::path::PathBuf;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{
    SystemTimeToTzSpecificLocalTime, TzSpecificLocalTimeToSystemTime,
};

use crate::sys::{app_dir, log};

const DEFAULT_MOCK: &str = include_str!("../mock.json");

#[derive(Deserialize, Default)]
struct MockFile {
    #[serde(default)]
    days: HashMap<String, MockDay>,
    #[serde(default)]
    mails: Vec<Mail>,
}

#[derive(Deserialize, Default)]
struct MockDay {
    #[serde(default)]
    events: Vec<MockEvent>,
    #[serde(default)]
    tasks: Vec<Task>,
}

#[derive(Deserialize)]
struct MockEvent {
    start: String,
    end: String,
    title: String,
    #[serde(default)]
    color: String,
    #[serde(default)]
    meet: Option<String>,
}

#[derive(Deserialize, Clone, Default)]
pub struct Task {
    pub title: String,
    #[serde(default = "default_priority")]
    pub priority: u8,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub late: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
}

#[derive(Deserialize, Clone)]
pub struct Mail {
    pub from: String,
    pub subject: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default = "yes")]
    pub unread: bool,
}

fn yes() -> bool {
    true
}

pub struct Event {
    pub start: u32,
    pub end: u32,
    pub title: String,
    pub color: u32,
    pub meet: Option<String>,
    pub link: Option<String>,
    pub all_day: bool,
    pub meta: Option<EventMeta>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct EventMeta {
    pub id: String,
    pub cal: String,
    #[serde(default)]
    pub recurring: Option<String>,
    #[serde(default)]
    pub organizer: Option<String>,
    #[serde(default)]
    pub guests: usize,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub tz: Option<String>,
    pub from: (i32, u32),
    pub to: (i32, u32),
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CalInfo {
    pub id: String,
    pub name: String,
    pub color: u32,
    pub writable: bool,
    pub primary: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LiveEvent {
    pub day: i32,
    pub start: u32,
    pub end: u32,
    pub title: String,
    pub color: u32,
    pub meet: Option<String>,
    pub link: Option<String>,
    pub all_day: bool,
    #[serde(default)]
    pub meta: Option<EventMeta>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LiveTask {
    pub id: String,
    pub title: String,
    pub priority: u8,
    pub day: i32,
    pub done: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LiveMail {
    pub id: String,
    pub from: String,
    pub subject: String,
    pub link: String,
    #[serde(default = "yes")]
    pub unread: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct MailDetail {
    pub from: String,
    pub subject: String,
    pub date: String,
    pub body: String,
    pub link: String,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Snapshot {
    pub mock: bool,
    pub google_connected: bool,
    pub google_note: Option<String>,
    pub mail_note: Option<String>,
    pub todoist_note: Option<String>,
    pub cal_range: Option<(i32, i32)>,
    pub events: Vec<LiveEvent>,
    pub tasks_loaded: bool,
    pub tasks: Vec<LiveTask>,
    pub mails_loaded: bool,
    pub mails: Vec<LiveMail>,
    pub dismissed: Vec<String>,
    pub email: String,
    #[serde(default)]
    pub calendars: Vec<CalInfo>,
}

#[derive(Default)]
pub struct Day {
    pub events: Vec<Event>,
    pub tasks: Vec<Task>,
}

#[derive(Default)]
pub struct Store {
    pub days: HashMap<i32, Day>,
    pub mails: Vec<Mail>,
    path: PathBuf,
    mtime: Option<SystemTime>,
    anchor: i32,
    live: Option<Snapshot>,
    dirty: bool,
}

fn default_priority() -> u8 {
    4
}

fn mock_path() -> PathBuf {
    if let Some(p) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("mock.json")))
        .filter(|p| p.exists())
    {
        return p;
    }
    let p = app_dir().join("mock.json");
    if !p.exists() {
        let _ = std::fs::write(&p, DEFAULT_MOCK);
    }
    p
}

fn parse_time(s: &str) -> u32 {
    let (h, m) = s.split_once(':').unwrap_or((s, "0"));
    h.trim().parse::<u32>().unwrap_or(0) * 60 + m.trim().parse::<u32>().unwrap_or(0)
}

fn parse_color(s: &str) -> u32 {
    match s {
        "tomato" => 0xd50000,
        "flamingo" => 0xe67c73,
        "tangerine" => 0xf4511e,
        "banana" => 0xf6bf26,
        "sage" => 0x33b679,
        "basil" => 0x0b8043,
        "peacock" => 0x039be5,
        "blueberry" => 0x3f51b5,
        "lavender" => 0x7986cb,
        "grape" => 0x8e24aa,
        "graphite" => 0x616161,
        _ => u32::from_str_radix(s.trim_start_matches('#'), 16).unwrap_or(0x039be5),
    }
}

fn parse_day_key(key: &str, today: i32) -> Option<i32> {
    if let Ok(off) = key.trim_start_matches('+').parse::<i32>() {
        return Some(today + off);
    }
    let mut it = key.split('-').map(|p| p.parse::<i32>().ok());
    match (it.next()?, it.next()?, it.next()?) {
        (Some(y), Some(m), Some(d)) => Some(days_from_civil(y, m as u32, d as u32)),
        _ => None,
    }
}

pub fn late_label(due: i32, today: i32) -> String {
    match today - due {
        1 => "Yesterday".to_string(),
        2..=6 => weekday(due).to_string(),
        _ => {
            let (_, m, d) = civil_from_days(due);
            format!("{} {d}", &MONTHS[m as usize - 1][..3])
        }
    }
}

pub fn build_live(s: &Snapshot, today: i32) -> (HashMap<i32, Day>, Vec<Mail>) {
    let mut days: HashMap<i32, Day> = HashMap::new();
    if s.google_note.is_none() {
        for e in &s.events {
            days.entry(e.day).or_default().events.push(Event {
                start: e.start,
                end: e.end,
                title: e.title.clone(),
                color: e.color,
                meet: e.meet.clone(),
                link: e.link.clone(),
                all_day: e.all_day,
                meta: e.meta.clone(),
            });
        }
    }
    if s.todoist_note.is_none() {
        let mut tasks: Vec<&LiveTask> = s.tasks.iter().collect();
        tasks.sort_by_key(|t| (t.day >= today, t.priority));
        for t in tasks {
            let overdue = !t.done && t.day < today;
            let day = if overdue { today } else { t.day };
            days.entry(day).or_default().tasks.push(Task {
                title: t.title.clone(),
                priority: t.priority,
                done: t.done,
                late: overdue.then(|| late_label(t.day, today)),
                id: Some(t.id.clone()),
            });
        }
    }
    for d in days.values_mut() {
        d.events.sort_by_key(|e| (!e.all_day, e.start, e.end));
    }
    let mails = if s.google_note.is_none() && s.mail_note.is_none() {
        s.mails
            .iter()
            .filter(|m| !s.dismissed.contains(&m.id))
            .map(|m| Mail {
                from: m.from.clone(),
                subject: m.subject.clone(),
                id: Some(m.id.clone()),
                link: Some(m.link.clone()),
                unread: m.unread,
            })
            .collect()
    } else {
        Vec::new()
    };
    (days, mails)
}

impl Store {
    pub fn set_live(&mut self, s: Snapshot) {
        if s.mock && self.live.is_none() {
            return;
        }
        self.live = (!s.mock).then_some(s);
        self.dirty = true;
        self.mtime = None;
    }

    pub fn is_live(&self) -> bool {
        self.live.is_some()
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.live.as_ref()
    }

    pub fn calendars(&self) -> Vec<CalInfo> {
        match &self.live {
            Some(s) => s.calendars.clone(),
            None => vec![CalInfo {
                id: "sample".into(),
                name: "Sample".into(),
                color: 0x039be5,
                writable: true,
                primary: true,
            }],
        }
    }

    pub fn google_connected(&self) -> bool {
        self.live.as_ref().is_some_and(|s| s.google_connected)
    }

    pub fn covers(&self, day: i32) -> bool {
        match &self.live {
            None => true,
            Some(s) => {
                s.google_note.is_some() || s.cal_range.is_some_and(|(a, b)| day >= a && day <= b)
            }
        }
    }

    pub fn cal_note(&self, day: i32) -> Option<&str> {
        let s = self.live.as_ref()?;
        if let Some(n) = &s.google_note {
            return Some(n);
        }
        (!self.covers(day)).then_some("Loading.")
    }

    pub fn task_note(&self) -> Option<&str> {
        let s = self.live.as_ref()?;
        if let Some(n) = &s.todoist_note {
            return Some(n);
        }
        (!s.tasks_loaded).then_some("Loading.")
    }

    pub fn mail_note(&self) -> Option<&str> {
        let s = self.live.as_ref()?;
        if let Some(n) = s.google_note.as_ref().or(s.mail_note.as_ref()) {
            return Some(n);
        }
        (!s.mails_loaded).then_some("Loading.")
    }

    pub fn complete(&mut self, id: &str) {
        if let Some(t) = self
            .live
            .as_mut()
            .and_then(|s| s.tasks.iter_mut().find(|t| t.id == id))
        {
            t.done = true;
        }
    }

    pub fn refresh(&mut self, today: i32) -> bool {
        if let Some(s) = &self.live {
            if !self.dirty && self.anchor == today {
                return false;
            }
            (self.days, self.mails) = build_live(s, today);
            self.dirty = false;
            self.anchor = today;
            return true;
        }
        if self.path.as_os_str().is_empty() || !self.path.exists() {
            self.path = mock_path();
        }
        let mtime = std::fs::metadata(&self.path)
            .and_then(|m| m.modified())
            .ok();
        if mtime == self.mtime && self.anchor == today && !self.dirty {
            return false;
        }
        self.dirty = false;
        self.mtime = mtime;
        self.anchor = today;
        let text = std::fs::read_to_string(&self.path).unwrap_or_default();
        let file: MockFile = match serde_json::from_str(&text) {
            Ok(f) => f,
            Err(e) => {
                log(&format!("mock.json parse error: {e}"));
                return false;
            }
        };
        self.days.clear();
        for (key, d) in file.days {
            let Some(day) = parse_day_key(&key, today) else {
                continue;
            };
            let mut events: Vec<Event> = d
                .events
                .into_iter()
                .map(|e| Event {
                    start: parse_time(&e.start),
                    end: parse_time(&e.end),
                    title: e.title,
                    color: parse_color(&e.color),
                    meet: e.meet.filter(|m| !m.is_empty()),
                    link: None,
                    all_day: false,
                    meta: None,
                })
                .collect();
            events.sort_by_key(|e| e.start);
            self.days.insert(
                day,
                Day {
                    events,
                    tasks: d.tasks,
                },
            );
        }
        self.mails = file.mails;
        log(&format!("mock data loaded from {}", self.path.display()));
        true
    }
}

pub fn days_from_civil(y: i32, m: u32, d: u32) -> i32 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 } as i32;
    let doy = (153 * mp + 2) / 5 + d as i32 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn civil_from_days(z: i32) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i32::from(m <= 2), m, d)
}

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub fn weekday(day: i32) -> &'static str {
    WEEKDAYS[(day + 4).rem_euclid(7) as usize]
}

pub fn day_label(day: i32) -> String {
    let (_, m, d) = civil_from_days(day);
    format!("{}, {} {}", weekday(day), MONTHS[m as usize - 1], d)
}

fn systemtime(day: i32, minute: u32) -> SYSTEMTIME {
    let (y, m, d) = civil_from_days(day);
    SYSTEMTIME {
        wYear: y as u16,
        wMonth: m as u16,
        wDay: d as u16,
        wHour: (minute / 60) as u16,
        wMinute: (minute % 60) as u16,
        ..Default::default()
    }
}

pub fn local_midnight_utc(day: i32) -> String {
    let local = systemtime(day, 0);
    let mut utc = SYSTEMTIME::default();
    if unsafe { TzSpecificLocalTimeToSystemTime(None, &local, &mut utc) }.is_err() {
        utc = local;
    }
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:00Z",
        utc.wYear, utc.wMonth, utc.wDay, utc.wHour, utc.wMinute
    )
}

pub fn local_offset(day: i32, minute: u32) -> i32 {
    let local = systemtime(day, minute);
    let mut utc = SYSTEMTIME::default();
    if unsafe { TzSpecificLocalTimeToSystemTime(None, &local, &mut utc) }.is_err() {
        return 0;
    }
    let u = days_from_civil(utc.wYear as i32, utc.wMonth as u32, utc.wDay as u32) as i64 * 1440
        + utc.wHour as i64 * 60
        + utc.wMinute as i64;
    (day as i64 * 1440 + minute as i64 - u) as i32
}

pub fn ymd(day: i32) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn rfc3339_local(day: i32, minute: u32, offset: i32) -> String {
    let day = day + (minute / 1440) as i32;
    let minute = minute % 1440;
    let sign = if offset < 0 { '-' } else { '+' };
    let o = offset.unsigned_abs();
    format!(
        "{}T{:02}:{:02}:00{sign}{:02}:{:02}",
        ymd(day),
        minute / 60,
        minute % 60,
        o / 60,
        o % 60
    )
}

pub fn utc_to_local(secs: i64) -> (i32, u32) {
    let day = secs.div_euclid(86400) as i32;
    let minute = (secs.rem_euclid(86400) / 60) as u32;
    let utc = systemtime(day, minute);
    let mut local = SYSTEMTIME::default();
    if unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut local) }.is_err() {
        return (day, minute);
    }
    (
        days_from_civil(local.wYear as i32, local.wMonth as u32, local.wDay as u32),
        local.wHour as u32 * 60 + local.wMinute as u32,
    )
}

pub fn parse_date(s: &str) -> Option<i32> {
    let s = s.get(..10)?;
    let mut it = s.split('-');
    let y = it.next()?.parse().ok()?;
    let m: u32 = it.next()?.parse().ok()?;
    let d: u32 = it.next()?.parse().ok()?;
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| days_from_civil(y, m, d))
}

pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let day = parse_date(s)?;
    let rest = s.get(10..)?.strip_prefix(['T', 't', ' '])?;
    let h: i64 = rest.get(0..2)?.parse().ok()?;
    let mi: i64 = rest.get(3..5)?.parse().ok()?;
    let sec: i64 = rest.get(6..8).and_then(|x| x.parse().ok()).unwrap_or(0);
    let tz = rest
        .get(5..)?
        .trim_start_matches(|c: char| c == ':' || c == '.' || c.is_ascii_digit());
    let offset = match tz.as_bytes().first() {
        None | Some(b'Z') | Some(b'z') => 0,
        Some(&sign) => {
            let oh: i64 = tz.get(1..3)?.parse().ok()?;
            let om: i64 = tz.get(4..6).and_then(|x| x.parse().ok()).unwrap_or(0);
            let o = oh * 3600 + om * 60;
            if sign == b'-' {
                -o
            } else {
                o
            }
        }
    };
    Some(day as i64 * 86400 + h * 3600 + mi * 60 + sec - offset)
}

pub fn now() -> (i32, u32) {
    let t = unsafe { GetLocalTime() };
    (
        days_from_civil(t.wYear as i32, t.wMonth as u32, t.wDay as u32),
        t.wHour as u32 * 60 + t.wMinute as u32,
    )
}

pub fn hm(m: u32) -> String {
    format!("{}:{:02}", m / 60, m % 60)
}

pub fn duration(a: u32, b: u32) -> String {
    let d = b.saturating_sub(a);
    match (d / 60, d % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        let d = days_from_civil(2026, 12, 9);
        assert_eq!(civil_from_days(d), (2026, 12, 9));
        assert_eq!(day_label(d), "Wednesday, December 9");
        assert_eq!(
            day_label(days_from_civil(2024, 2, 29)),
            "Thursday, February 29"
        );
    }

    #[test]
    fn durations() {
        assert_eq!(duration(660, 675), "15 min");
        assert_eq!(duration(1170, 1260), "1 h 30");
        assert_eq!(duration(600, 660), "1 h");
        assert_eq!(hm(570), "9:30");
    }

    #[test]
    fn keys() {
        assert_eq!(parse_day_key("-1", 100), Some(99));
        assert_eq!(parse_day_key("+2", 100), Some(102));
        assert_eq!(
            parse_day_key("2026-12-09", 0),
            Some(days_from_civil(2026, 12, 9))
        );
    }

    #[test]
    fn rfc3339() {
        let d = days_from_civil(2026, 12, 10) as i64 * 86400;
        assert_eq!(
            parse_rfc3339("2026-12-10T09:30:00Z"),
            Some(d + 9 * 3600 + 1800)
        );
        assert_eq!(
            parse_rfc3339("2026-12-10T09:30:00+01:00"),
            Some(d + 8 * 3600 + 1800)
        );
        assert_eq!(
            parse_rfc3339("2026-12-10T09:30:00.000-05:30"),
            Some(d + 15 * 3600)
        );
        assert_eq!(parse_rfc3339("2026-12-10"), None);
        assert_eq!(
            parse_date("2026-12-10T10:00:00.000000"),
            Some(d as i32 / 86400)
        );
        assert_eq!(parse_date("nope"), None);
    }

    #[test]
    fn local_rfc3339() {
        let d = days_from_civil(2026, 12, 11);
        assert_eq!(rfc3339_local(d, 930, 60), "2026-12-11T15:30:00+01:00");
        assert_eq!(rfc3339_local(d, 1440, 120), "2026-12-12T00:00:00+02:00");
        assert_eq!(rfc3339_local(d, 75, -330), "2026-12-11T01:15:00-05:30");
        assert_eq!(ymd(d), "2026-12-11");
    }

    #[test]
    fn late_labels() {
        let t = days_from_civil(2026, 12, 10);
        assert_eq!(late_label(t - 1, t), "Yesterday");
        assert_eq!(late_label(t - 3, t), "Monday");
        assert_eq!(late_label(t - 9, t), "Dec 1");
    }

    #[test]
    fn live_snapshot_layout() {
        let t = 1000;
        let snap = Snapshot {
            cal_range: Some((t - 1, t + 7)),
            events: vec![
                LiveEvent {
                    day: t,
                    start: 600,
                    end: 660,
                    title: "B".into(),
                    color: 1,
                    meet: None,
                    link: None,
                    all_day: false,
                    meta: None,
                },
                LiveEvent {
                    day: t,
                    start: 0,
                    end: 1440,
                    title: "A".into(),
                    color: 1,
                    meet: None,
                    link: None,
                    all_day: true,
                    meta: None,
                },
            ],
            tasks_loaded: true,
            tasks: vec![
                LiveTask {
                    id: "1".into(),
                    title: "today p4".into(),
                    priority: 4,
                    day: t,
                    done: false,
                },
                LiveTask {
                    id: "2".into(),
                    title: "late".into(),
                    priority: 3,
                    day: t - 1,
                    done: false,
                },
                LiveTask {
                    id: "3".into(),
                    title: "done yesterday".into(),
                    priority: 1,
                    day: t - 1,
                    done: true,
                },
            ],
            mails_loaded: true,
            mails: vec![
                LiveMail {
                    id: "m1".into(),
                    from: "A".into(),
                    subject: "s".into(),
                    link: "l".into(),
                    unread: true,
                },
                LiveMail {
                    id: "m2".into(),
                    from: "B".into(),
                    subject: "s".into(),
                    link: "l".into(),
                    unread: false,
                },
            ],
            dismissed: vec!["m1".into()],
            ..Default::default()
        };
        let (days, mails) = build_live(&snap, t);
        let today = &days[&t];
        assert_eq!(today.events[0].title, "A");
        assert_eq!(today.tasks[0].title, "late");
        assert_eq!(today.tasks[0].late.as_deref(), Some("Yesterday"));
        assert_eq!(today.tasks[1].title, "today p4");
        assert!(days[&(t - 1)].tasks[0].done);
        assert_eq!(mails.len(), 1);
        assert_eq!(mails[0].from, "B");
        assert!(!mails[0].unread);

        let mut off = snap.clone();
        off.google_note = Some("x".into());
        off.todoist_note = Some("y".into());
        let (days, mails) = build_live(&off, t);
        assert!(days.is_empty());
        assert!(mails.is_empty());
    }

    #[test]
    fn store_notes() {
        let mut s = Store::default();
        assert!(s.cal_note(0).is_none());
        assert!(s.task_note().is_none());
        s.set_live(Snapshot {
            google_note: Some("Not connected.".into()),
            ..Default::default()
        });
        assert_eq!(s.cal_note(0), Some("Not connected."));
        assert_eq!(s.mail_note(), Some("Not connected."));
        assert_eq!(s.task_note(), Some("Loading."));
        s.set_live(Snapshot {
            cal_range: Some((5, 10)),
            ..Default::default()
        });
        assert!(s.cal_note(7).is_none());
        assert_eq!(s.cal_note(11), Some("Loading."));
        s.set_live(Snapshot {
            mock: true,
            ..Default::default()
        });
        assert!(!s.is_live());
        assert!(s.dirty);
        s.dirty = false;
        s.set_live(Snapshot {
            mock: true,
            ..Default::default()
        });
        assert!(!s.dirty, "sample data edits survive a sample-only refresh");
    }

    #[test]
    fn default_mock_parses() {
        let f: MockFile = serde_json::from_str(DEFAULT_MOCK).unwrap();
        assert_eq!(f.days.len(), 3);
        assert_eq!(f.mails.len(), 2);
    }
}
