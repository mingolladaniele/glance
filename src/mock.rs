//! Runtime mock calendar data for the Week/Day views (`GLANCE_MOCK=1` or `--mock`).
//!
//! Mock mode never talks to Google: `sync::Handle::mock()` drops all commands and
//! returns no snapshots or replies.

use crate::data::{days_from_civil, CalInfo};
use crate::events::{CalEvent, EventStore};

pub const BLUE: u32 = 0x4285f4;
pub const GREEN: u32 = 0x33b679;
pub const YELLOW: u32 = 0xf6bf26;
pub const LAVENDER: u32 = 0xb39ddb;
pub const CORAL: u32 = 0xe67c73;
pub const SKY: u32 = 0x039be5;

/// Clock used in mock mode: Tuesday 15 December 2026, 11:15 local time.
pub fn today() -> i32 {
    days_from_civil(2026, 12, 15)
}

pub fn now_minutes() -> u32 {
    11 * 60 + 15
}

pub fn enabled() -> bool {
    enabled_from(
        std::env::var("GLANCE_MOCK").ok().as_deref(),
        std::env::args().skip(1),
    )
}

fn enabled_from(env: Option<&str>, args: impl IntoIterator<Item = String>) -> bool {
    if let Some(v) = env {
        if matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ) {
            return true;
        }
    }
    args.into_iter().any(|a| a == "--mock")
}

pub fn clock() -> Option<(i32, u32)> {
    enabled().then(|| (today(), now_minutes()))
}

/// Monday of the reference mock week (14 December 2026).
pub fn monday() -> i32 {
    today() - 1
}

pub fn calendars() -> Vec<CalInfo> {
    vec![
        CalInfo {
            id: "Work".into(),
            name: "Work".into(),
            color: BLUE,
            primary: true,
            writable: true,
        },
        CalInfo {
            id: "Personal".into(),
            name: "Personal".into(),
            color: GREEN,
            primary: false,
            writable: true,
        },
        CalInfo {
            id: "Studio".into(),
            name: "Studio".into(),
            color: YELLOW,
            primary: false,
            writable: true,
        },
    ]
}

/// The worst-case day (Thursday 24 December 2026): eight timed events, long
/// titles and overlapping pairs.
#[allow(dead_code)]
pub fn worst_case_day() -> i32 {
    monday() + 10
}

pub fn store() -> EventStore {
    EventStore::from_events(events())
}

struct Spec {
    id: &'static str,
    offset: i32,
    all_day: bool,
    start: u32,
    end: u32,
    title: &'static str,
    color: u32,
    calendar: &'static str,
    readonly: bool,
    series: Option<&'static str>,
    notes: &'static str,
}

pub fn events() -> Vec<CalEvent> {
    let m = monday();
    let specs = [
        // Week of the prototype sample.
        Spec { id: "mock-studio-planning", offset: -5, all_day: false, start: 600, end: 660, title: "Studio planning", color: BLUE, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-priorities", offset: 0, all_day: false, start: 540, end: 570, title: "Weekly priorities", color: BLUE, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-photography", offset: 0, all_day: false, start: 900, end: 960, title: "Photography shortlist", color: LAVENDER, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-marta", offset: 1, all_day: true, start: 0, end: 1440, title: "Marta in Madrid", color: LAVENDER, calendar: "Personal", readonly: false, series: None, notes: "" },
        Spec { id: "mock-standup-w1-tue", offset: 1, all_day: false, start: 510, end: 540, title: "Team stand-up", color: BLUE, calendar: "Work", readonly: false, series: Some("team-standup"), notes: "" },
        Spec { id: "mock-critique", offset: 1, all_day: false, start: 570, end: 630, title: "Design critique", color: GREEN, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-elena", offset: 1, all_day: false, start: 600, end: 630, title: "Call with Elena", color: CORAL, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-luca", offset: 1, all_day: false, start: 720, end: 780, title: "Lunch with Luca", color: YELLOW, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-accessibility", offset: 1, all_day: false, start: 840, end: 930, title: "Accessibility review for the new onboarding flow and account settings", color: BLUE, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-product-sync", offset: 1, all_day: false, start: 960, end: 1005, title: "Product sync", color: GREEN, calendar: "Work", readonly: false, series: None, notes: "Review onboarding feedback and agree on the next release date." },
        Spec { id: "mock-tennis", offset: 1, all_day: false, start: 1080, end: 1140, title: "Tennis", color: CORAL, calendar: "Personal", readonly: false, series: None, notes: "" },
        Spec { id: "mock-studio-closed", offset: 3, all_day: true, start: 0, end: 1440, title: "Studio closed", color: YELLOW, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-research", offset: 3, all_day: false, start: 660, end: 720, title: "Research interviews", color: SKY, calendar: "Work", readonly: true, series: None, notes: "" },
        Spec { id: "mock-budget", offset: 3, all_day: false, start: 840, end: 900, title: "Budget review", color: BLUE, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-retro", offset: 4, all_day: false, start: 540, end: 630, title: "Sprint retrospective", color: GREEN, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-final-files", offset: 4, all_day: false, start: 990, end: 1020, title: "Send final files", color: LAVENDER, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-family", offset: 6, all_day: false, start: 720, end: 810, title: "Family lunch", color: CORAL, calendar: "Personal", readonly: false, series: None, notes: "" },
        // Next week, so prev/next week navigation has data.
        Spec { id: "mock-team-planning", offset: 7, all_day: false, start: 600, end: 660, title: "Team planning", color: BLUE, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-standup-w2", offset: 8, all_day: false, start: 510, end: 540, title: "Team stand-up", color: BLUE, calendar: "Work", readonly: false, series: Some("team-standup"), notes: "" },
        Spec { id: "mock-travel", offset: 9, all_day: true, start: 0, end: 1440, title: "Travel", color: YELLOW, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-standup-w3", offset: 15, all_day: false, start: 510, end: 540, title: "Team stand-up", color: BLUE, calendar: "Work", readonly: false, series: Some("team-standup"), notes: "" },
        // Worst-case day: Thursday 24 December, 8 events, overlaps and long titles.
        Spec { id: "mock-worst-1", offset: 10, all_day: false, start: 480, end: 570, title: "Quarterly planning review with the whole product team and design", color: BLUE, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-worst-2", offset: 10, all_day: false, start: 540, end: 600, title: "Customer escalation follow-up call", color: CORAL, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-worst-3", offset: 10, all_day: false, start: 600, end: 675, title: "Design system audit and cleanup of legacy components", color: GREEN, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-worst-4", offset: 10, all_day: false, start: 660, end: 705, title: "Interview: senior backend engineer", color: SKY, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-worst-5", offset: 10, all_day: false, start: 720, end: 780, title: "Lunch and learn: accessibility in practice", color: YELLOW, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-worst-6", offset: 10, all_day: false, start: 810, end: 900, title: "Budget forecast review for the new fiscal year", color: LAVENDER, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-worst-7", offset: 10, all_day: false, start: 915, end: 945, title: "One on one with the new joiner", color: GREEN, calendar: "Work", readonly: false, series: None, notes: "" },
        Spec { id: "mock-worst-8", offset: 10, all_day: false, start: 960, end: 1050, title: "Prepare demo for the all-hands and stakeholder update", color: BLUE, calendar: "Work", readonly: false, series: None, notes: "" },
    ];
    specs
        .into_iter()
        .map(|s| CalEvent {
            id: s.id.to_string(),
            day: m + s.offset,
            start: s.start,
            end: s.end,
            all_day: s.all_day,
            title: s.title.to_string(),
            color: s.color,
            calendar: s.calendar.to_string(),
            notes: s.notes.to_string(),
            readonly: s.readonly,
            series: s.series.map(str::to_string),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_parsing() {
        assert!(enabled_from(Some("1"), []));
        assert!(enabled_from(Some("true"), []));
        assert!(enabled_from(None, ["--mock".to_string()]));
        assert!(!enabled_from(Some("0"), []));
        assert!(!enabled_from(Some(""), ["--other".to_string()]));
    }

    #[test]
    fn clock_is_fixed_tuesday() {
        assert_eq!(crate::data::weekday(today()), "Tuesday");
        assert_eq!(now_minutes(), 675);
        assert_eq!(monday(), today() - 1);
    }

    #[test]
    fn sample_week_has_expected_events() {
        let s = store();
        let tue = s.on(today());
        assert_eq!(tue.len(), 8);
        assert!(tue.iter().any(|e| e.all_day && e.title == "Marta in Madrid"));
        assert!(tue.iter().any(|e| e.series.as_deref() == Some("team-standup")));
        assert!(tue.iter().any(|e| e.title.starts_with("Accessibility review")));
        let product = tue.iter().find(|e| e.title == "Product sync").unwrap();
        assert_eq!((product.start, product.end), (960, 1005));
        assert_eq!(product.calendar, "Work");
        let research = s.on(monday() + 3).into_iter().find(|e| e.title == "Research interviews").unwrap();
        assert!(research.readonly);
    }

    #[test]
    fn worst_case_day_has_eight_events_and_overlaps() {
        let s = store();
        let list: Vec<_> = s.on(worst_case_day()).into_iter().filter(|e| !e.all_day).collect();
        assert_eq!(list.len(), 8);
        assert_eq!(list.iter().filter(|e| e.title.len() > 40).count(), 5);
        let overlaps = list
            .iter()
            .enumerate()
            .filter(|(i, a)| list.iter().skip(i + 1).any(|b| b.start < a.end && b.end > a.start))
            .count();
        assert!(overlaps >= 2);
    }
}
