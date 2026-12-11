use serde::Deserialize;

use crate::data::{parse_date, parse_rfc3339, LiveTask};
use crate::net::{call, parse, Body, NetErr};
use crate::secure::pct;

const API: &str = "https://api.todoist.com/api/v1";
const MAX_PAGES: usize = 10;

#[derive(Deserialize)]
struct Page {
    #[serde(default, alias = "items")]
    results: Vec<ApiTask>,
    #[serde(default)]
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
struct ApiTask {
    id: String,
    content: String,
    #[serde(default = "one")]
    priority: u8,
    #[serde(default)]
    due: Option<Due>,
    #[serde(default)]
    checked: bool,
    #[serde(default)]
    completed_at: Option<String>,
}

#[derive(Deserialize)]
struct Due {
    date: String,
}

fn one() -> u8 {
    1
}

fn ui_priority(api: u8) -> u8 {
    5 - api.clamp(1, 4)
}

/// The inverse of [`ui_priority`]: the value Todoist stores for a UI priority.
fn api_priority(ui: u8) -> u8 {
    5 - ui.clamp(1, 4)
}

/// Splits the optional priority token out of a new task title.
///
/// A token is `p1`..`p4` as a whole word, in any case; the first one found is
/// removed from the title and the spaces it leaves behind are collapsed. The
/// priority is in the UI scale, where 1 is the highest, and defaults to 4 when
/// no token is given. Returns `None` when nothing but a token was typed, so an
/// input like `p1` alone does not create a task.
pub fn parse_new_task(text: &str) -> Option<(String, u8)> {
    let mut priority = 4;
    let mut found = false;
    let mut words: Vec<&str> = Vec::new();
    for word in text.split_whitespace() {
        if !found {
            if let Some(p) = token_priority(word) {
                priority = p;
                found = true;
                continue;
            }
        }
        words.push(word);
    }
    let title = words.join(" ");
    (!title.is_empty()).then_some((title, priority))
}

fn token_priority(word: &str) -> Option<u8> {
    let b = word.as_bytes();
    if b.len() != 2 || !b[0].eq_ignore_ascii_case(&b'p') {
        return None;
    }
    match b[1] {
        b'1'..=b'4' => Some(b[1] - b'0'),
        _ => None,
    }
}

pub fn parse_active(text: &str, out: &mut Vec<LiveTask>) -> Result<Option<String>, NetErr> {
    let p: Page = parse(text)?;
    for t in p.results {
        if t.checked {
            continue;
        }
        let Some(day) = t.due.as_ref().and_then(|d| parse_date(&d.date)) else {
            continue;
        };
        out.push(LiveTask {
            id: t.id,
            title: t.content,
            priority: ui_priority(t.priority),
            day,
            done: false,
        });
    }
    Ok(p.next_cursor.filter(|c| !c.is_empty()))
}

pub fn parse_completed(
    text: &str,
    to_local: &dyn Fn(i64) -> (i32, u32),
    out: &mut Vec<LiveTask>,
) -> Result<Option<String>, NetErr> {
    let p: Page = parse(text)?;
    for t in p.results {
        let Some(day) = t
            .completed_at
            .as_deref()
            .and_then(parse_rfc3339)
            .map(|s| to_local(s).0)
        else {
            continue;
        };
        out.push(LiveTask {
            id: t.id,
            title: t.content,
            priority: ui_priority(t.priority),
            day,
            done: true,
        });
    }
    Ok(p.next_cursor.filter(|c| !c.is_empty()))
}

pub fn task_link(id: &str) -> String {
    format!("https://app.todoist.com/app/task/{}", pct(id))
}

fn auth(req: ureq::Request, token: &str) -> ureq::Request {
    req.set("Authorization", &format!("Bearer {token}"))
}

pub fn fetch_active(agent: &ureq::Agent, token: &str) -> Result<Vec<LiveTask>, NetErr> {
    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut req = auth(agent.get(&format!("{API}/tasks")), token).query("limit", "200");
        if let Some(c) = &cursor {
            req = req.query("cursor", c);
        }
        cursor = parse_active(&call(req, None)?, &mut out)?;
        if cursor.is_none() {
            break;
        }
    }
    Ok(out)
}

pub fn fetch_completed(
    agent: &ureq::Agent,
    token: &str,
    since: &str,
    until: &str,
    to_local: &dyn Fn(i64) -> (i32, u32),
) -> Result<Vec<LiveTask>, NetErr> {
    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut req = auth(
            agent.get(&format!("{API}/tasks/completed/by_completion_date")),
            token,
        )
        .query("since", since)
        .query("until", until)
        .query("limit", "200");
        if let Some(c) = &cursor {
            req = req.query("cursor", c);
        }
        cursor = parse_completed(&call(req, None)?, to_local, &mut out)?;
        if cursor.is_none() {
            break;
        }
    }
    Ok(out)
}

pub fn close(agent: &ureq::Agent, token: &str, id: &str) -> Result<(), NetErr> {
    let req = auth(agent.post(&format!("{API}/tasks/{}/close", pct(id))), token);
    call(req, Some(Body::Empty)).map(|_| ())
}

pub fn add(
    agent: &ureq::Agent,
    token: &str,
    title: &str,
    date: &str,
    priority: u8,
) -> Result<(), NetErr> {
    let req = auth(agent.post(&format!("{API}/tasks")), token);
    let body = serde_json::json!({
        "content": title,
        "due_date": date,
        "priority": api_priority(priority),
    });
    call(req, Some(Body::Json(body))).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::days_from_civil;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!(
            "{}/tests/fixtures/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    #[test]
    fn active_tasks() {
        let mut out = Vec::new();
        let next = parse_active(&fixture("todoist_tasks.json"), &mut out).unwrap();
        assert_eq!(next.as_deref(), Some("cursor-2"));
        assert_eq!(out.len(), 3, "tasks without a due date are skipped");
        let d = days_from_civil(2026, 12, 10);
        assert_eq!(out[0].title, "Reply about the contract");
        assert_eq!((out[0].priority, out[0].day), (1, d - 1));
        assert_eq!((out[1].priority, out[1].day), (2, d));
        assert_eq!((out[2].priority, out[2].day), (4, d + 1));
        assert!(out.iter().all(|t| !t.done));
    }

    #[test]
    fn completed_tasks() {
        let mut out = Vec::new();
        let utc = |s: i64| ((s / 86400) as i32, ((s % 86400) / 60) as u32);
        let next = parse_completed(&fixture("todoist_completed.json"), &utc, &mut out).unwrap();
        assert_eq!(next, None);
        assert_eq!(out.len(), 1);
        assert!(out[0].done);
        assert_eq!(out[0].day, days_from_civil(2026, 12, 9));
        assert_eq!(out[0].priority, 3);
    }

    #[test]
    fn empty_page() {
        let mut out = Vec::new();
        assert_eq!(
            parse_active("{\"results\":[],\"next_cursor\":null}", &mut out).unwrap(),
            None
        );
        assert!(parse_active("<html>", &mut out).is_err());
    }

    #[test]
    fn new_task_priority_tokens() {
        let p = parse_new_task;
        let s = |t: &str, n: u8| Some((t.to_string(), n));
        assert_eq!(p("spesa p1"), s("spesa", 1));
        assert_eq!(p("P2 chiamare"), s("chiamare", 2));
        assert_eq!(p("p4 x"), s("x", 4));
        assert_eq!(p("p1"), None, "a token alone leaves no title");
        assert_eq!(p("capitolo p1x"), s("capitolo p1x", 4), "whole words only");
        assert_eq!(p("apple p1"), s("apple", 1));
        assert_eq!(p("  call   bank  p3 "), s("call bank", 3));
        assert_eq!(p("spesa"), s("spesa", 4));
    }

    #[test]
    fn card_priority_matches_api() {
        let (title, ui) = parse_new_task("spesa p1").expect("a title");
        assert_eq!(title, "spesa");
        assert_eq!(ui, 1, "P1 is the highest priority in the UI scale");
        assert_eq!(api_priority(ui), 4, "Todoist stores P1 as 4");
        for ui in 1..=4 {
            assert_eq!(ui_priority(api_priority(ui)), ui);
        }
    }

    #[test]
    fn links() {
        assert_eq!(
            task_link("task-0001"),
            "https://app.todoist.com/app/task/task-0001"
        );
    }
}
