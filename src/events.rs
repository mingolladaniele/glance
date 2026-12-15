//! In-memory calendar event store shared by the Day and Week views.
//!
//! Phase 1 of the week view keeps this store pure data: no network, no Google.
//! In mock mode (`GLANCE_MOCK=1`) it is the only calendar source. Phase 2 modules
//! (`week_drag`, `week_actions`) mutate it through the API below.

#![allow(dead_code)]

use crate::data::{Event, EventMeta};

#[derive(Clone, Debug, PartialEq)]
pub struct CalEvent {
    pub id: String,
    pub day: i32,
    /// Minutes from local midnight (0..=1440). All-day events use 0..1440.
    pub start: u32,
    pub end: u32,
    pub all_day: bool,
    pub title: String,
    pub color: u32,
    pub calendar: String,
    pub notes: String,
    pub readonly: bool,
    /// Shared id of a repeating series, e.g. "team-standup".
    pub series: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Only this occurrence.
    This,
    /// Every occurrence sharing the event's `series` id.
    Series,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EventPatch {
    pub title: Option<String>,
    pub day: Option<i32>,
    pub start: Option<u32>,
    pub end: Option<u32>,
    pub all_day: Option<bool>,
    pub color: Option<u32>,
    pub calendar: Option<String>,
    pub notes: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewEvent {
    pub title: String,
    pub day: i32,
    pub start: u32,
    pub end: u32,
    pub all_day: bool,
    pub color: u32,
    pub calendar: String,
    pub notes: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    NotFound,
    ReadOnly,
    InvalidRange,
}

#[derive(Clone, Debug, Default)]
pub struct EventStore {
    events: Vec<CalEvent>,
    next_id: u32,
}

impl CalEvent {
    pub fn timed(&self) -> bool {
        !self.all_day && self.end > self.start
    }

    /// View of the event for the existing Day view and the event form.
    pub fn to_data(&self) -> Event {
        let (start, end) = if self.all_day {
            (0, 1440)
        } else {
            (self.start, self.end.min(1440))
        };
        Event {
            start,
            end,
            title: self.title.clone(),
            color: self.color,
            meet: None,
            link: None,
            all_day: self.all_day,
            meta: Some(EventMeta {
                id: self.id.clone(),
                cal: self.calendar.clone(),
                recurring: self.series.clone(),
                organizer: None,
                guests: 0,
                location: String::new(),
                notes: self.notes.clone(),
                tz: None,
                from: (self.day, start),
                to: (self.day + (end / 1440) as i32, end % 1440),
            }),
        }
    }

    /// Adapter for real (Google) data already in `data::Store`.
    pub fn from_data(day: i32, index: usize, e: &Event) -> Self {
        let (id, calendar, notes, series) = match &e.meta {
            Some(m) => (
                m.id.clone(),
                m.cal.clone(),
                m.notes.clone(),
                m.recurring.clone(),
            ),
            None => (format!("live-{day}-{index}"), "Primary".to_string(), String::new(), None),
        };
        Self {
            id,
            day: e.meta.as_ref().map_or(day, |m| m.from.0),
            start: if e.all_day { 0 } else { e.start },
            end: if e.all_day { 1440 } else { e.end },
            all_day: e.all_day,
            title: e.title.clone(),
            color: e.color,
            calendar,
            notes,
            readonly: false,
            series,
        }
    }
}

impl EventStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_events(events: Vec<CalEvent>) -> Self {
        let mut s = Self {
            events,
            next_id: 1,
        };
        s.next_id = s
            .events
            .iter()
            .filter_map(|e| e.id.strip_prefix("evt-")?.parse::<u32>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        s
    }

    pub fn all(&self) -> &[CalEvent] {
        &self.events
    }

    pub fn get(&self, id: &str) -> Option<&CalEvent> {
        self.events.iter().find(|e| e.id == id)
    }

    /// Events of one day, all-day first, then by start time.
    pub fn on(&self, day: i32) -> Vec<&CalEvent> {
        let mut list: Vec<&CalEvent> = self.events.iter().filter(|e| e.day == day).collect();
        list.sort_by(|a, b| {
            (!a.all_day, a.start, a.end, a.id.as_str()).cmp(&(
                !b.all_day,
                b.start,
                b.end,
                b.id.as_str(),
            ))
        });
        list
    }

    pub fn create(&mut self, spec: NewEvent) -> String {
        let id = format!("evt-{}", self.next_id);
        self.next_id += 1;
        let (start, end) = if spec.all_day {
            (0, 1440)
        } else {
            (spec.start, spec.end.min(1440).max(spec.start + 1).min(1440))
        };
        self.events.push(CalEvent {
            id: id.clone(),
            day: spec.day,
            start,
            end,
            all_day: spec.all_day,
            title: spec.title,
            color: spec.color,
            calendar: spec.calendar,
            notes: spec.notes,
            readonly: false,
            series: None,
        });
        id
    }

    fn positions(&self, id: &str, scope: Scope) -> Result<Vec<usize>, StoreError> {
        let index = self
            .events
            .iter()
            .position(|e| e.id == id)
            .ok_or(StoreError::NotFound)?;
        if self.events[index].readonly {
            return Err(StoreError::ReadOnly);
        }
        Ok(match scope {
            Scope::This => vec![index],
            Scope::Series => match &self.events[index].series {
                Some(series) => self
                    .events
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.series.as_deref() == Some(series.as_str()))
                    .map(|(i, _)| i)
                    .collect(),
                None => vec![index],
            },
        })
    }

    /// Change title, day, time, all-day, color, calendar or notes.
    pub fn update_event(
        &mut self,
        id: &str,
        patch: EventPatch,
        scope: Scope,
    ) -> Result<(), StoreError> {
        let positions = self.positions(id, scope)?;
        let anchor = positions[0];
        let delta_day = patch.day.map_or(0, |d| d - self.events[anchor].day);
        for &i in &positions {
            let e = &mut self.events[i];
            if let Some(t) = patch.title.clone() {
                e.title = t;
            }
            if let Some(d) = patch.day {
                e.day = if scope == Scope::Series && i != anchor {
                    e.day + delta_day
                } else {
                    d
                };
            }
            if let Some(a) = patch.all_day {
                e.all_day = a;
            }
            if let Some(s) = patch.start {
                e.start = s;
            }
            if let Some(en) = patch.end {
                e.end = en;
            }
            if let Some(c) = patch.color {
                e.color = c;
            }
            if let Some(c) = patch.calendar.clone() {
                e.calendar = c;
            }
            if let Some(n) = patch.notes.clone() {
                e.notes = n;
            }
            if e.all_day {
                e.start = 0;
                e.end = 1440;
            } else if e.end <= e.start || e.end > 1440 {
                return Err(StoreError::InvalidRange);
            }
        }
        Ok(())
    }

    /// Move an event to `to_day` at `new_start`, preserving its duration.
    pub fn move_event(
        &mut self,
        id: &str,
        to_day: i32,
        new_start: u32,
        scope: Scope,
    ) -> Result<(), StoreError> {
        let positions = self.positions(id, scope)?;
        let anchor = positions[0];
        let delta_day = to_day - self.events[anchor].day;
        let dur = self.events[anchor]
            .end
            .saturating_sub(self.events[anchor].start)
            .min(1440 - new_start.min(1440));
        for &i in &positions {
            let e = &mut self.events[i];
            if e.all_day {
                e.day = if i == anchor { to_day } else { e.day + delta_day };
                continue;
            }
            if new_start >= 1440 || dur == 0 {
                return Err(StoreError::InvalidRange);
            }
            e.day = if i == anchor { to_day } else { e.day + delta_day };
            e.start = new_start;
            e.end = new_start + dur;
        }
        Ok(())
    }

    /// Resize a timed event (and its series) to a new start/end.
    pub fn resize_event(
        &mut self,
        id: &str,
        new_start: u32,
        new_end: u32,
        scope: Scope,
    ) -> Result<(), StoreError> {
        let positions = self.positions(id, scope)?;
        if new_end <= new_start || new_end > 1440 {
            return Err(StoreError::InvalidRange);
        }
        for &i in &positions {
            let e = &mut self.events[i];
            if e.all_day {
                return Err(StoreError::InvalidRange);
            }
            e.start = new_start;
            e.end = new_end;
        }
        Ok(())
    }

    /// Create an independent copy at the same day and time.
    pub fn duplicate_event(&mut self, id: &str) -> Result<String, StoreError> {
        let source = self.get(id).cloned().ok_or(StoreError::NotFound)?;
        let new_id = format!("evt-{}", self.next_id);
        self.next_id += 1;
        let source_readonly = source.readonly;
        let mut copy = source;
        copy.id = new_id.clone();
        copy.title = format!("{} (copy)", copy.title);
        copy.readonly = false;
        copy.series = None;
        if source_readonly {
            copy.calendar = "Personal".to_string();
        }
        self.events.push(copy);
        Ok(new_id)
    }

    pub fn delete_event(&mut self, id: &str, scope: Scope) -> Result<(), StoreError> {
        let positions = self.positions(id, scope)?;
        for &i in positions.iter().rev() {
            self.events.remove(i);
        }
        Ok(())
    }
}

/// Adapter used by the Week view in real mode.
pub fn from_data_days(days: &std::collections::HashMap<i32, crate::data::Day>, day: i32) -> Vec<CalEvent> {
    let mut list: Vec<CalEvent> = days
        .get(&day)
        .map(|d| {
            d.events
                .iter()
                .enumerate()
                .map(|(i, e)| CalEvent::from_data(day, i, e))
                .collect()
        })
        .unwrap_or_default();
    list.sort_by(|a, b| {
        (!a.all_day, a.start, a.end, a.id.as_str()).cmp(&(
            !b.all_day,
            b.start,
            b.end,
            b.id.as_str(),
        ))
    });
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> EventStore {
        EventStore::from_events(vec![
            CalEvent {
                id: "a".into(),
                day: 10,
                start: 510,
                end: 540,
                all_day: false,
                title: "Stand-up".into(),
                color: 0x4285f4,
                calendar: "Work".into(),
                notes: String::new(),
                readonly: false,
                series: Some("standup".into()),
            },
            CalEvent {
                id: "b".into(),
                day: 17,
                start: 510,
                end: 540,
                all_day: false,
                title: "Stand-up".into(),
                color: 0x4285f4,
                calendar: "Work".into(),
                notes: String::new(),
                readonly: false,
                series: Some("standup".into()),
            },
            CalEvent {
                id: "c".into(),
                day: 10,
                start: 0,
                end: 1440,
                all_day: true,
                title: "Trip".into(),
                color: 0xb39ddb,
                calendar: "Personal".into(),
                notes: String::new(),
                readonly: false,
                series: None,
            },
            CalEvent {
                id: "r".into(),
                day: 10,
                start: 660,
                end: 720,
                all_day: false,
                title: "Interview".into(),
                color: 0x039be5,
                calendar: "Work".into(),
                notes: String::new(),
                readonly: true,
                series: None,
            },
        ])
    }

    #[test]
    fn day_order_puts_all_day_first() {
        let s = sample();
        let ids: Vec<&str> = s.on(10).iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["c", "a", "r"]);
        assert!(s.on(99).is_empty());
    }

    #[test]
    fn create_update_move_resize() {
        let mut s = sample();
        let id = s.create(NewEvent {
            title: "New".into(),
            day: 10,
            start: 600,
            end: 660,
            all_day: false,
            color: 0x33b679,
            calendar: "Work".into(),
            notes: String::new(),
        });
        s.update_event(
            &id,
            EventPatch {
                title: Some("Renamed".into()),
                ..Default::default()
            },
            Scope::This,
        )
        .unwrap();
        assert_eq!(s.get(&id).unwrap().title, "Renamed");
        s.move_event(&id, 11, 750, Scope::This).unwrap();
        let e = s.get(&id).unwrap();
        assert_eq!((e.day, e.start, e.end), (11, 750, 810));
        s.resize_event(&id, 780, 900, Scope::This).unwrap();
        let e = s.get(&id).unwrap();
        assert_eq!((e.start, e.end), (780, 900));
        assert_eq!(
            s.resize_event(&id, 900, 800, Scope::This),
            Err(StoreError::InvalidRange)
        );
        assert_eq!(s.move_event(&id, 11, 1440, Scope::This), Err(StoreError::InvalidRange));
    }

    #[test]
    fn series_scope_moves_every_occurrence() {
        let mut s = sample();
        s.move_event("a", 12, 600, Scope::Series).unwrap();
        assert_eq!(s.get("a").unwrap().day, 12);
        assert_eq!((s.get("b").unwrap().day, s.get("b").unwrap().start), (19, 600));
        s.resize_event("a", 615, 645, Scope::Series).unwrap();
        assert_eq!((s.get("b").unwrap().start, s.get("b").unwrap().end), (615, 645));
        s.move_event("a", 13, 615, Scope::This).unwrap();
        assert_eq!(s.get("b").unwrap().day, 19);
    }

    #[test]
    fn readonly_delete_duplicate_roundtrip() {
        let mut s = sample();
        assert_eq!(
            s.delete_event("r", Scope::This),
            Err(StoreError::ReadOnly)
        );
        assert_eq!(
            s.update_event("r", EventPatch::default(), Scope::This),
            Err(StoreError::ReadOnly)
        );
        let copy = s.duplicate_event("r").unwrap();
        let c = s.get(&copy).unwrap();
        assert_eq!(c.title, "Interview (copy)");
        assert!(!c.readonly);
        assert_eq!(c.calendar, "Personal");
        let copy2 = s.duplicate_event("a").unwrap();
        assert_eq!(s.get(&copy2).unwrap().series, None);
        s.delete_event("a", Scope::This).unwrap();
        assert!(s.get("a").is_none());
        assert!(s.get("b").is_some());
        s.delete_event("b", Scope::Series).unwrap();
        assert!(s.get("b").is_none());
        assert_eq!(s.delete_event("missing", Scope::This), Err(StoreError::NotFound));
    }

    #[test]
    fn data_adapter_roundtrip() {
        let s = sample();
        let ev = s.get("c").unwrap().to_data();
        assert_eq!(ev.meta.as_ref().unwrap().from, (10, 0));
        assert_eq!(ev.meta.as_ref().unwrap().to, (11, 0));
        let back = CalEvent::from_data(10, 0, &ev);
        assert_eq!(back.id, "c");
        assert!(back.all_day);
        assert_eq!((back.start, back.end), (0, 1440));
    }
}
