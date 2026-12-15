//! Live mode for the Week view: mirror the Google snapshot into the shared
//! `EventStore`, plan Google Calendar writes from local changes, keep the
//! pre-write backup and the append-only write log.
//!
//! All network calls happen in `sync`; this module is pure planning and local
//! file bookkeeping so it can be unit tested without touching a calendar.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::data::{self, EventMeta, LiveEvent, Snapshot};
use crate::events::{CalEvent, EventStore};
use crate::google::WriteErr;
use crate::sys::{app_dir, log};
use crate::ui::week::monday_of;
use crate::ui::{Panel, ViewMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveMethod {
    Insert,
    Patch,
    Delete,
}

impl LiveMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            LiveMethod::Insert => "POST",
            LiveMethod::Patch => "PATCH",
            LiveMethod::Delete => "DELETE",
        }
    }
}

#[derive(Clone, Debug)]
pub struct LiveOp {
    pub method: LiveMethod,
    pub cal: String,
    pub from_cal: Option<String>,
    pub id: Option<String>,
    pub tag: Option<String>,
    pub body: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Created {
    pub tag: Option<String>,
    pub cal: String,
    pub id: String,
}

/// Build the local Week store and event metadata map from a live snapshot.
/// Read-only rules match the mock: events organised by someone else and
/// events on calendars we cannot write are not editable.
pub fn panel_events(snap: &Snapshot) -> (EventStore, HashMap<String, EventMeta>) {
    let mut events = Vec::new();
    let mut meta = HashMap::new();
    if snap.google_note.is_none() && !snap.mock {
        for le in &snap.events {
            let (id, cal, series, notes, readonly) = match &le.meta {
                Some(m) => {
                    let writable = snap
                        .calendars
                        .iter()
                        .find(|c| c.id == m.cal)
                        .is_some_and(|c| c.writable);
                    let readonly = m.organizer.is_some() || !writable;
                    meta.entry(m.id.clone()).or_insert_with(|| m.clone());
                    (
                        m.id.clone(),
                        m.cal.clone(),
                        m.recurring.clone(),
                        m.notes.clone(),
                        readonly,
                    )
                }
                None => (
                    format!("live-{}-{}", le.day, events.len()),
                    "primary".to_string(),
                    None,
                    String::new(),
                    true,
                ),
            };
            events.push(CalEvent {
                id,
                day: le.day,
                start: if le.all_day { 0 } else { le.start },
                end: if le.all_day { 1440 } else { le.end },
                all_day: le.all_day,
                title: le.title.clone(),
                color: le.color,
                calendar: cal,
                notes,
                readonly,
                series,
            });
        }
    }
    (EventStore::from_events(events), meta)
}

/// Replace the lazy live view input with the actual `Panel` store.
pub fn sync_panel(panel: &mut Panel) {
    let Some(snap) = panel.store.snapshot().cloned() else {
        return;
    };
    let (events, meta) = panel_events(&snap);
    panel.events = events;
    for (id, m) in meta {
        panel.live_meta.insert(id, m);
    }
}

/// Event view for the edit form, enriched with the live metadata.
pub fn event_for_form(ev: &CalEvent, meta: Option<&EventMeta>) -> data::Event {
    let mut e = ev.to_data();
    if let Some(m) = meta {
        let mut mm = m.clone();
        mm.id = ev.id.clone();
        mm.cal = ev.calendar.clone();
        mm.recurring = ev.series.clone();
        mm.notes = ev.notes.clone();
        let end = if ev.all_day { 1440 } else { ev.end };
        mm.from = (ev.day, if ev.all_day { 0 } else { ev.start });
        mm.to = (ev.day + (end / 1440) as i32, end % 1440);
        e.meta = Some(mm);
    }
    e
}

fn writable_calendar(cal: &str, calendars: &[data::CalInfo]) -> String {
    if calendars.iter().any(|c| c.id == cal && c.writable) {
        return cal.to_string();
    }
    calendars
        .iter()
        .find(|c| c.primary && c.writable)
        .or_else(|| calendars.iter().find(|c| c.writable))
        .map_or_else(|| cal.to_string(), |c| c.id.clone())
}

fn time_value(day: i32, minute: u32, all_day: bool, tz: Option<&str>, prev_all_day: Option<bool>) -> Value {
    let mut m = Map::new();
    if all_day {
        m.insert("date".into(), json!(data::ymd(day)));
        if prev_all_day == Some(false) {
            m.insert("dateTime".into(), Value::Null);
        }
    } else {
        let (d, mi) = (day + (minute / 1440) as i32, minute % 1440);
        m.insert(
            "dateTime".into(),
            json!(data::rfc3339_local(d, mi, data::local_offset(d, mi))),
        );
        if prev_all_day == Some(true) {
            m.insert("date".into(), Value::Null);
        }
        if let Some(tz) = tz {
            m.insert("timeZone".into(), json!(tz));
        }
    }
    Value::Object(m)
}

/// Google event body for `ev`. `prev` is the event before this change
/// (PATCH switching all-day/timed needs explicit nulls); None builds an insert.
pub fn event_body(ev: &CalEvent, meta: Option<&EventMeta>, prev: Option<&CalEvent>) -> Value {
    let tz = meta.and_then(|m| m.tz.as_deref());
    let prev_all_day = prev.map(|p| p.all_day);
    let end = if ev.all_day { 1440 } else { ev.end };
    let mut b = Map::new();
    b.insert("summary".into(), json!(ev.title.trim()));
    b.insert(
        "start".into(),
        time_value(ev.day, if ev.all_day { 0 } else { ev.start }, ev.all_day, tz, prev_all_day),
    );
    b.insert(
        "end".into(),
        time_value(
            ev.day + (end / 1440) as i32,
            end % 1440,
            ev.all_day,
            tz,
            prev_all_day,
        ),
    );
    if let Some(m) = meta {
        b.insert("location".into(), json!(m.location));
    }
    if !ev.notes.is_empty() || prev.is_some_and(|p| p.notes != ev.notes) {
        b.insert("description".into(), json!(ev.notes.trim()));
    }
    Value::Object(b)
}

/// Plan the Google writes taking the local store from `before` to `after`.
pub fn plan(
    before: &EventStore,
    after: &EventStore,
    meta: &HashMap<String, EventMeta>,
    calendars: &[data::CalInfo],
) -> Vec<LiveOp> {
    let before_events: HashMap<&str, &CalEvent> =
        before.all().iter().map(|e| (e.id.as_str(), e)).collect();
    let after_events: HashMap<&str, &CalEvent> =
        after.all().iter().map(|e| (e.id.as_str(), e)).collect();
    let mut ops: Vec<LiveOp> = Vec::new();
    let mut seen_insert: HashSet<String> = HashSet::new();
    let mut seen_patch: HashSet<String> = HashSet::new();
    let mut seen_delete: HashSet<(String, String)> = HashSet::new();

    for ev in after.all() {
        match before_events.get(ev.id.as_str()) {
            None => {
                if !seen_insert.insert(ev.id.clone()) {
                    continue;
                }
                let m = meta.get(&ev.id);
                let cal = writable_calendar(&ev.calendar, calendars);
                ops.push(LiveOp {
                    method: LiveMethod::Insert,
                    cal,
                    from_cal: None,
                    id: None,
                    tag: Some(ev.id.clone()),
                    body: Some(event_body(ev, m, None)),
                });
            }
            Some(prev) if *prev != ev => {
                if prev.readonly || ev.readonly {
                    continue;
                }
                if !seen_patch.insert(ev.id.clone()) {
                    continue;
                }
                let m = meta.get(&ev.id);
                ops.push(LiveOp {
                    method: LiveMethod::Patch,
                    cal: ev.calendar.clone(),
                    from_cal: (prev.calendar != ev.calendar).then(|| prev.calendar.clone()),
                    id: Some(ev.id.clone()),
                    tag: None,
                    body: Some(event_body(ev, m, Some(prev))),
                });
            }
            _ => {}
        }
    }
    for ev in before.all() {
        if after_events.contains_key(ev.id.as_str()) || ev.readonly {
            continue;
        }
        if ev.id.starts_with("evt-") {
            continue;
        }
        if !seen_delete.insert((ev.calendar.clone(), ev.id.clone())) {
            continue;
        }
        ops.push(LiveOp {
            method: LiveMethod::Delete,
            cal: ev.calendar.clone(),
            from_cal: None,
            id: Some(ev.id.clone()),
            tag: None,
            body: None,
        });
    }
    ops
}

/// Root folder receiving backups and the write log: the preview folder set by
/// `GLANCE_BACKUP_DIR`, or the parent of a `data` app directory.
pub fn backup_root() -> PathBuf {
    if let Some(d) = std::env::var_os("GLANCE_BACKUP_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let dir = app_dir();
    if dir.file_name().and_then(|s| s.to_str()) == Some("data") {
        dir.parent().map_or(dir.clone(), Path::to_path_buf)
    } else {
        dir
    }
}

pub fn stamp() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

pub fn visible_week_start(panel: &Panel) -> i32 {
    if panel.mode == ViewMode::Week {
        panel.week_geom.week_start
    } else {
        monday_of(panel.day)
    }
}

/// Save the visible week's live events once before the first write of a run.
pub fn save_backup(snap: &Snapshot, week_start: i32, root: &Path) -> Result<PathBuf, String> {
    let dir = root.join("backups");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let events: Vec<&LiveEvent> = snap
        .events
        .iter()
        .filter(|e| e.day >= week_start && e.day < week_start + 7)
        .collect();
    let body = json!({
        "taken_at": stamp(),
        "week_start": week_start,
        "week_first_day": data::ymd(week_start),
        "week_last_day": data::ymd(week_start + 6),
        "events": events,
    });
    let path = dir.join(format!("{}.json", stamp()));
    let text = serde_json::to_string_pretty(&body).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(path)
}

fn event_json(ev: &CalEvent, meta: Option<&EventMeta>) -> Value {
    json!({
        "id": ev.id,
        "calendar": ev.calendar,
        "day": ev.day,
        "date": data::ymd(ev.day),
        "start": ev.start,
        "end": ev.end,
        "all_day": ev.all_day,
        "title": ev.title,
        "notes": ev.notes,
        "color": ev.color,
        "readonly": ev.readonly,
        "series": ev.series,
        "location": meta.map(|m| m.location.clone()),
        "timezone": meta.and_then(|m| m.tz.clone()),
        "recurring_series": meta.and_then(|m| m.recurring.clone()),
    })
}

fn op_json(op: &LiveOp) -> Value {
    json!({
        "method": op.method.as_str(),
        "calendar": op.cal,
        "from_calendar": op.from_cal,
        "id": op.id,
        "tag": op.tag,
        "body": op.body,
    })
}

pub struct LogRecord<'a> {
    pub label: &'a str,
    pub ops: &'a [LiveOp],
    pub before: &'a EventStore,
    pub after: &'a EventStore,
    pub meta: &'a HashMap<String, EventMeta>,
    pub result: &'a str,
    pub error: Option<&'a str>,
}

/// Append one write entry with the affected before/after events and the exact
/// Google requests so the change can be reverted by hand.
pub fn append_log(root: &Path, rec: &LogRecord<'_>) -> Result<(), String> {
    let LogRecord {
        label,
        ops,
        before,
        after,
        meta,
        result,
        error,
    } = rec;
    let affected: HashSet<String> = ops
        .iter()
        .filter_map(|op| op.id.clone().or_else(|| op.tag.clone()))
        .collect();
    let before_events: Vec<Value> = before
        .all()
        .iter()
        .filter(|e| affected.contains(&e.id))
        .map(|e| event_json(e, meta.get(&e.id)))
        .collect();
    let after_events: Vec<Value> = after
        .all()
        .iter()
        .filter(|e| affected.contains(&e.id))
        .map(|e| event_json(e, meta.get(&e.id)))
        .collect();
    let entry = json!({
        "at": stamp(),
        "op": label,
        "result": result,
        "error": error,
        "ops": ops.iter().map(op_json).collect::<Vec<_>>(),
        "before": before_events,
        "after": after_events,
    });
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let path = root.join("write-log.jsonl");
    let line = serde_json::to_string(&entry).map_err(|e| e.to_string())?;
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    writeln!(f, "{line}").map_err(|e| e.to_string())?;
    log(&format!(
        "week write logged: {label} {} ({} ops)",
        result,
        ops.len()
    ));
    Ok(())
}

pub fn error_line(err: WriteErr) -> &'static str {
    match err {
        WriteErr::Offline => "Not saved: no connection",
        WriteErr::Scope => "Not saved: reconnect Google",
        WriteErr::Reconnect => "Not saved: Google sign-in expired",
        WriteErr::Api => "Not saved: Google refused the change",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::CalInfo;

    fn cals() -> Vec<CalInfo> {
        vec![
            CalInfo {
                id: "work".into(),
                name: "Work".into(),
                color: 0x4285f4,
                writable: true,
                primary: true,
            },
            CalInfo {
                id: "shared".into(),
                name: "Shared".into(),
                color: 0x33b679,
                writable: false,
                primary: false,
            },
        ]
    }

    fn event(id: &str, day: i32, start: u32, end: u32, cal: &str) -> CalEvent {
        CalEvent {
            id: id.into(),
            day,
            start,
            end,
            all_day: false,
            title: "Sync".into(),
            color: 0x4285f4,
            calendar: cal.into(),
            notes: String::new(),
            readonly: false,
            series: None,
        }
    }

    fn meta(id: &str, cal: &str) -> HashMap<String, EventMeta> {
        let mut m = HashMap::new();
        m.insert(
            id.into(),
            EventMeta {
                id: id.into(),
                cal: cal.into(),
                tz: Some("Europe/Madrid".into()),
                location: "Room 1".into(),
                ..Default::default()
            },
        );
        m
    }

    fn snapshot() -> Snapshot {
        let m = EventMeta {
            id: "ev1".into(),
            cal: "work".into(),
            recurring: Some("master".into()),
            organizer: Some("Alex".into()),
            ..Default::default()
        };
        Snapshot {
            google_connected: true,
            calendars: cals(),
            events: vec![
                LiveEvent {
                    day: 10,
                    start: 540,
                    end: 570,
                    title: "Stand-up".into(),
                    color: 0x4285f4,
                    meet: None,
                    link: None,
                    all_day: false,
                    meta: Some(m),
                },
                LiveEvent {
                    day: 10,
                    start: 600,
                    end: 660,
                    title: "Mine".into(),
                    color: 0x4285f4,
                    meet: None,
                    link: None,
                    all_day: false,
                    meta: Some(EventMeta {
                        id: "ev2".into(),
                        cal: "work".into(),
                        ..Default::default()
                    }),
                },
                LiveEvent {
                    day: 11,
                    start: 600,
                    end: 660,
                    title: "Shared".into(),
                    color: 0x4285f4,
                    meet: None,
                    link: None,
                    all_day: false,
                    meta: Some(EventMeta {
                        id: "ev3".into(),
                        cal: "shared".into(),
                        ..Default::default()
                    }),
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn drag_in_live_panel_plans_patch_and_undo_plans_inverse() {
        let (store, map) = panel_events(&snapshot());
        let mut panel = Panel::default();
        panel.mock = false;
        panel.events = store;
        panel.live_meta = map;
        let before = panel.events.clone();
        crate::week_actions::commit_drag(
            &mut panel,
            crate::week_drag::Pending {
                kind: crate::week_drag::DragKind::Move,
                id: "ev2".into(),
                day: 11,
                a: 660,
                b: 720,
                all_day: false,
            },
            crate::events::Scope::This,
        );
        assert!(panel
            .week_ui
            .status
            .as_deref()
            .is_some_and(|s| s.starts_with("Moved")));
        let ops = plan(&before, &panel.events, &panel.live_meta, &cals());
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].method, LiveMethod::Patch);
        assert_eq!(ops[0].id.as_deref(), Some("ev2"));
        let moved = panel.events.clone();
        assert!(crate::week_actions::undo(&mut panel));
        let back = plan(&moved, &panel.events, &panel.live_meta, &cals());
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].method, LiveMethod::Patch);
        let body = back[0].body.as_ref().unwrap().to_string();
        assert!(body.contains("1970-01-11T10:00:00"));
        assert!(body.contains("1970-01-11T11:00:00"));
        assert!(!body.contains("1970-01-12T11:00:00"));
    }

    #[test]
    fn live_store_applies_readonly_and_series_rules() {
        let (store, map) = panel_events(&snapshot());
        assert_eq!(store.all().len(), 3);
        let organizer = store.get("ev1").unwrap();
        assert!(organizer.readonly);
        assert_eq!(organizer.series.as_deref(), Some("master"));
        assert!(!store.get("ev2").unwrap().readonly);
        assert!(store.get("ev3").unwrap().readonly);
        assert_eq!(map.len(), 3);
    }

    #[test]
    fn plan_moves_patch_start_end_and_keeps_timezone() {
        let before = EventStore::from_events(vec![event("ev2", 10, 600, 660, "work")]);
        let after = EventStore::from_events(vec![event("ev2", 11, 660, 720, "work")]);
        let ops = plan(&before, &after, &meta("ev2", "work"), &cals());
        assert_eq!(ops.len(), 1);
        let op = &ops[0];
        assert_eq!(op.method, LiveMethod::Patch);
        assert_eq!(op.cal, "work");
        assert_eq!(op.id.as_deref(), Some("ev2"));
        let body = op.body.as_ref().unwrap();
        assert_eq!(body["summary"], "Sync");
        assert_eq!(body["start"]["timeZone"], "Europe/Madrid");
        assert!(body["start"]["dateTime"].as_str().unwrap().starts_with("1970-"));
        assert_eq!(body["location"], "Room 1");
    }

    #[test]
    fn plan_duplicate_inserts_into_writable_calendar_and_tags_temp_id() {
        let before = EventStore::from_events(vec![event("ev2", 10, 600, 660, "work")]);
        let mut after = before.clone();
        let temp = after.duplicate_event("ev2").unwrap();
        assert!(temp.starts_with("evt-"));
        let ops = plan(&before, &after, &meta("ev2", "work"), &cals());
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].method, LiveMethod::Insert);
        assert_eq!(ops[0].cal, "work");
        assert_eq!(ops[0].tag.as_deref(), Some(temp.as_str()));
        assert_eq!(ops[0].body.as_ref().unwrap()["summary"], "Sync (copy)");
    }

    #[test]
    fn plan_duplicate_of_readonly_falls_back_to_primary_writable() {
        let mut ro = event("ev3", 10, 600, 660, "shared");
        ro.readonly = true;
        let before = EventStore::from_events(vec![ro]);
        let mut after = before.clone();
        let _ = after.duplicate_event("ev3").unwrap();
        let ops = plan(&before, &after, &meta("ev3", "shared"), &cals());
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].method, LiveMethod::Insert);
        assert_eq!(ops[0].cal, "work");
    }

    #[test]
    fn plan_series_delete_removes_every_occurrence_once() {
        let mut a = event("m_1", 10, 540, 570, "work");
        let mut b = event("m_2", 17, 540, 570, "work");
        a.series = Some("m".into());
        b.series = Some("m".into());
        let before = EventStore::from_events(vec![a, b]);
        let mut after = before.clone();
        after.delete_event("m_1", crate::events::Scope::Series).unwrap();
        let ops = plan(&before, &after, &HashMap::new(), &cals());
        assert_eq!(ops.len(), 2);
        assert!(ops.iter().all(|o| o.method == LiveMethod::Delete));
    }

    #[test]
    fn plan_skips_unsent_temp_delete_and_readonly_changes() {
        let mut ro = event("ev3", 10, 600, 660, "shared");
        ro.readonly = true;
        let before = EventStore::from_events(vec![ro, event("evt-1", 10, 500, 530, "work")]);
        let after = EventStore::from_events(vec![]);
        let ops = plan(&before, &after, &HashMap::new(), &cals());
        assert!(ops.is_empty());
    }

    #[test]
    fn plan_undo_reinserts_deleted_event_and_patches_moved_event() {
        let before = EventStore::from_events(vec![event("ev2", 11, 660, 720, "work")]);
        let after = EventStore::from_events(vec![
            event("ev2", 10, 600, 660, "work"),
            event("ev4", 12, 540, 600, "work"),
        ]);
        let mut m = meta("ev2", "work");
        m.insert(
            "ev4".into(),
            EventMeta {
                id: "ev4".into(),
                cal: "work".into(),
                ..Default::default()
            },
        );
        let ops = plan(&before, &after, &m, &cals());
        assert_eq!(ops.len(), 2);
        assert!(ops
            .iter()
            .any(|o| o.method == LiveMethod::Insert && o.tag.as_deref() == Some("ev4")));
        assert!(ops
            .iter()
            .any(|o| o.method == LiveMethod::Patch && o.id.as_deref() == Some("ev2")));
    }

    #[test]
    fn backup_contains_only_visible_week_events() {
        let root = std::env::temp_dir().join(format!("glance-test-{}", stamp()));
        let snap = snapshot();
        let path = save_backup(&snap, 10, &root).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["week_start"], 10);
        assert_eq!(v["events"].as_array().unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn write_log_appends_before_after_and_ops() {
        let root = std::env::temp_dir().join(format!("glance-test-log-{}", stamp()));
        let before = EventStore::from_events(vec![event("ev2", 10, 600, 660, "work")]);
        let mut after = before.clone();
        after.move_event("ev2", 11, 660, crate::events::Scope::This).unwrap();
        let ops = plan(&before, &after, &meta("ev2", "work"), &cals());
        append_log(
            &root,
            &LogRecord {
                label: "move",
                ops: &ops,
                before: &before,
                after: &after,
                meta: &meta("ev2", "work"),
                result: "ok",
                error: None,
            },
        )
        .unwrap();
        let text = std::fs::read_to_string(root.join("write-log.jsonl")).unwrap();
        let line: Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!(line["op"], "move");
        assert_eq!(line["result"], "ok");
        assert_eq!(line["ops"][0]["method"], "PATCH");
        assert_eq!(line["before"].as_array().unwrap().len(), 1);
        assert_eq!(line["after"].as_array().unwrap().len(), 1);
        assert_eq!(line["after"][0]["day"], 11);
        let _ = std::fs::remove_dir_all(&root);
    }
}
