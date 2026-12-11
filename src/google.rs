use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::data::{parse_date, parse_rfc3339, LiveEvent, LiveMail};
use crate::net::{call, parse, Body, NetErr};
use crate::secure::{b64url, pct, pct_decode, pkce_challenge, random};
use crate::sys::log;

pub const SCOPES: &str = "https://www.googleapis.com/auth/calendar.readonly https://www.googleapis.com/auth/gmail.readonly";
const AUTH: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN: &str = "https://oauth2.googleapis.com/token";
const CAL: &str = "https://www.googleapis.com/calendar/v3";
const GMAIL: &str = "https://gmail.googleapis.com/gmail/v1/users/me";
pub const MAIL_QUERY: &str = "in:inbox";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);

pub fn auth_url(client_id: &str, redirect: &str, challenge: &str, state: &str) -> String {
    let params = [
        ("client_id", client_id),
        ("redirect_uri", redirect),
        ("response_type", "code"),
        ("scope", SCOPES),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("state", state),
        ("access_type", "offline"),
        ("prompt", "consent"),
    ];
    let q: Vec<String> = params
        .iter()
        .map(|(k, v)| format!("{k}={}", pct(v)))
        .collect();
    format!("{AUTH}?{}", q.join("&"))
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    expires_in: u64,
    #[serde(default)]
    refresh_token: Option<String>,
}

pub struct Access {
    pub token: String,
    pub expires: Instant,
}

impl Access {
    fn from(t: &TokenResponse) -> Self {
        Access {
            token: t.access_token.clone(),
            expires: Instant::now() + Duration::from_secs(t.expires_in.saturating_sub(60).max(60)),
        }
    }
}

pub enum RefreshErr {
    Revoked,
    BadClient,
    Other(NetErr),
}

pub fn refresh(
    agent: &ureq::Agent,
    cid: &str,
    secret: &str,
    refresh_token: &str,
) -> Result<Access, RefreshErr> {
    let form = vec![
        ("client_id", cid),
        ("client_secret", secret),
        ("refresh_token", refresh_token),
        ("grant_type", "refresh_token"),
    ];
    match call(agent.post(TOKEN), Some(Body::Form(form))) {
        Ok(text) => parse::<TokenResponse>(&text)
            .map(|t| Access::from(&t))
            .map_err(RefreshErr::Other),
        Err(NetErr::Status(400 | 401, body)) if body.contains("invalid_grant") => {
            Err(RefreshErr::Revoked)
        }
        Err(NetErr::Status(400 | 401, body))
            if body.contains("invalid_client") || body.contains("unauthorized_client") =>
        {
            Err(RefreshErr::BadClient)
        }
        Err(e) => Err(RefreshErr::Other(e)),
    }
}

pub fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| pct_decode(v))
    })
}

fn respond(stream: &mut TcpStream, status: &str, msg: &str) {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Glance</title>\
         <body style=\"font:16px Segoe UI,sans-serif;background:#202020;color:#eee;\
         display:grid;place-items:center;height:90vh\"><p>{msg}</p>"
    );
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn read_request(stream: &mut TcpStream) -> Option<String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16384 {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let text = String::from_utf8_lossy(&buf);
    let line = text.lines().next()?;
    let mut parts = line.split(' ');
    (parts.next()? == "GET").then_some(())?;
    Some(parts.next()?.to_string())
}

pub fn connect(
    agent: &ureq::Agent,
    cid: &str,
    secret: &str,
    open: impl Fn(&str),
) -> Result<String, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}");
    let verifier = b64url(&random(48));
    let state = b64url(&random(16));
    let url = auth_url(cid, &redirect, &pkce_challenge(&verifier), &state);
    log(&format!(
        "google connect: browser opened, waiting on port {port}"
    ));
    open(&url);
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + LOGIN_TIMEOUT;
    while Instant::now() < deadline {
        let mut stream = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        let _ = stream.set_nonblocking(false);
        let Some(target) = read_request(&mut stream) else {
            continue;
        };
        let (path, query) = target.split_once('?').unwrap_or((&target, ""));
        if path != "/" {
            respond(&mut stream, "404 Not Found", "Not found.");
            continue;
        }
        if query_param(query, "state").as_deref() != Some(state.as_str()) {
            respond(
                &mut stream,
                "400 Bad Request",
                "Glance: this sign-in link is stale. Try Connect Google again.",
            );
            continue;
        }
        if let Some(err) = query_param(query, "error") {
            respond(
                &mut stream,
                "200 OK",
                "Glance was not connected. You can close this tab.",
            );
            return Err(format!("consent refused ({err})"));
        }
        let Some(code) = query_param(query, "code") else {
            respond(
                &mut stream,
                "400 Bad Request",
                "Glance: no code in the reply.",
            );
            continue;
        };
        let form = vec![
            ("client_id", cid),
            ("client_secret", secret),
            ("code", code.as_str()),
            ("code_verifier", verifier.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("grant_type", "authorization_code"),
        ];
        let result = call(agent.post(TOKEN), Some(Body::Form(form)))
            .and_then(|t| parse::<TokenResponse>(&t));
        return match result {
            Ok(TokenResponse {
                refresh_token: Some(r),
                ..
            }) => {
                respond(
                    &mut stream,
                    "200 OK",
                    "Glance is connected to Google. You can close this tab.",
                );
                Ok(r)
            }
            Ok(_) => {
                respond(
                    &mut stream,
                    "200 OK",
                    "Google sent no refresh token. Try Connect Google again.",
                );
                Err("no refresh token in reply".into())
            }
            Err(e) => {
                respond(
                    &mut stream,
                    "200 OK",
                    "Glance could not finish the sign-in. Check glance.log.",
                );
                Err(format!("token exchange failed: {e}"))
            }
        };
    }
    Err("timed out waiting for the browser".into())
}

const EVENT_COLORS: [u32; 11] = [
    0x7986cb, 0x33b679, 0x8e24aa, 0xe67c73, 0xf6bf26, 0xf4511e, 0x039be5, 0x616161, 0x3f51b5,
    0x0b8043, 0xd50000,
];

const CALENDAR_COLORS: [(u32, u32); 24] = [
    (0xac725e, 0x795548),
    (0xd06b64, 0xe67c73),
    (0xf83a22, 0xd50000),
    (0xfa573c, 0xf4511e),
    (0xff7537, 0xef6c00),
    (0xffad46, 0xf09300),
    (0x42d692, 0x009688),
    (0x16a765, 0x0b8043),
    (0x7bd148, 0x7cb342),
    (0xb3dc6c, 0xc0ca33),
    (0xfbe983, 0xe4c441),
    (0xfad165, 0xf6bf26),
    (0x92e1c0, 0x33b679),
    (0x9fe1e7, 0x039be5),
    (0x9fc6e7, 0x4285f4),
    (0x4986e7, 0x3f51b5),
    (0x9a9cff, 0x7986cb),
    (0xb99aff, 0xb39ddb),
    (0xc2c2c2, 0x616161),
    (0xcabdbf, 0xa79b8e),
    (0xcca6ac, 0xad1457),
    (0xf691b2, 0xd81b60),
    (0xcd74e6, 0x8e24aa),
    (0xa47ae2, 0x9e69af),
];

pub fn calendar_color(hex: &str) -> u32 {
    let c = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0x039be5);
    CALENDAR_COLORS
        .iter()
        .find(|(classic, _)| *classic == c)
        .map_or(c, |(_, modern)| *modern)
}

fn event_color(id: &str) -> Option<u32> {
    let i: usize = id.parse().ok()?;
    EVENT_COLORS.get(i.checked_sub(1)?).copied()
}

#[derive(Deserialize)]
struct CalList {
    #[serde(default)]
    items: Vec<CalItem>,
    #[serde(rename = "nextPageToken")]
    next: Option<String>,
}

#[derive(Deserialize)]
struct CalItem {
    id: String,
    #[serde(default, rename = "backgroundColor")]
    background: String,
    #[serde(default)]
    selected: bool,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    hidden: bool,
}

pub struct Calendar {
    pub id: String,
    pub color: u32,
}

pub fn parse_calendar_list(text: &str) -> Result<(Vec<Calendar>, Option<String>), NetErr> {
    let l: CalList = parse(text)?;
    let cals = l
        .items
        .into_iter()
        .filter(|c| (c.selected || c.primary) && !c.hidden)
        .map(|c| Calendar {
            color: calendar_color(&c.background),
            id: c.id,
        })
        .collect();
    Ok((cals, l.next))
}

#[derive(Deserialize)]
struct EventList {
    #[serde(default)]
    items: Vec<Ev>,
    #[serde(rename = "nextPageToken")]
    next: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Ev {
    status: Option<String>,
    summary: Option<String>,
    html_link: Option<String>,
    hangout_link: Option<String>,
    color_id: Option<String>,
    event_type: Option<String>,
    #[serde(rename = "iCalUID")]
    ical_uid: Option<String>,
    location: Option<String>,
    description: Option<String>,
    start: EvTime,
    end: EvTime,
    conference_data: Option<Conference>,
    attendees: Vec<Attendee>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct EvTime {
    date: Option<String>,
    date_time: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Conference {
    entry_points: Vec<EntryPoint>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct EntryPoint {
    entry_point_type: String,
    uri: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Attendee {
    #[serde(rename = "self")]
    is_self: bool,
    response_status: Option<String>,
}

const MEETING_HOSTS: [&str; 4] = [
    "meet.google.com/",
    "zoom.us/",
    "teams.microsoft.com/",
    "teams.live.com/",
];

pub fn find_meeting_url(text: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = text[from..].find("https://") {
        let start = from + i;
        let url: String = text[start..]
            .chars()
            .take_while(|c| !c.is_whitespace() && !"\"'<>()[]".contains(*c))
            .collect();
        if MEETING_HOSTS.iter().any(|h| url.contains(h)) {
            return Some(url.trim_end_matches(['.', ',', ';']).to_string());
        }
        from = start + 8;
    }
    None
}

fn join_link(e: &Ev) -> Option<String> {
    if let Some(h) = e.hangout_link.as_ref().filter(|h| !h.is_empty()) {
        return Some(h.clone());
    }
    if let Some(c) = &e.conference_data {
        if let Some(p) = c
            .entry_points
            .iter()
            .find(|p| p.entry_point_type == "video" && !p.uri.is_empty())
        {
            return Some(p.uri.clone());
        }
    }
    e.location
        .as_deref()
        .and_then(find_meeting_url)
        .or_else(|| e.description.as_deref().and_then(find_meeting_url))
}

fn with_authuser(link: &str, email: &str) -> String {
    if email.is_empty() {
        return link.to_string();
    }
    let sep = if link.contains('?') { '&' } else { '?' };
    format!("{link}{sep}authuser={}", pct(email))
}

pub fn parse_events(
    text: &str,
    cal_color: u32,
    range: (i32, i32),
    email: &str,
    to_local: &dyn Fn(i64) -> (i32, u32),
    seen: &mut HashSet<(String, i32, u32)>,
    out: &mut Vec<LiveEvent>,
) -> Result<Option<String>, NetErr> {
    let l: EventList = parse(text)?;
    for e in &l.items {
        if e.status.as_deref() == Some("cancelled")
            || e.event_type.as_deref() == Some("workingLocation")
            || e.attendees
                .iter()
                .any(|a| a.is_self && a.response_status.as_deref() == Some("declined"))
        {
            continue;
        }
        let title = e
            .summary
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "(No title)".into());
        let color = e
            .color_id
            .as_deref()
            .and_then(event_color)
            .unwrap_or(cal_color);
        let meet = join_link(e);
        let link = e.html_link.as_deref().map(|l| with_authuser(l, email));
        let uid = e.ical_uid.clone().unwrap_or_default();
        let mut push = |day: i32, start: u32, end: u32, all_day: bool| {
            if day < range.0 || day > range.1 {
                return;
            }
            if !uid.is_empty() && !seen.insert((uid.clone(), day, start)) {
                return;
            }
            out.push(LiveEvent {
                day,
                start,
                end,
                title: title.clone(),
                color,
                meet: meet.clone(),
                link: link.clone(),
                all_day,
            });
        };
        if let (Some(s), Some(en)) = (&e.start.date_time, &e.end.date_time) {
            let (Some(s), Some(en)) = (parse_rfc3339(s), parse_rfc3339(en)) else {
                continue;
            };
            let (sd, sm) = to_local(s);
            let (mut ed, mut em) = to_local(en.max(s));
            if em == 0 && ed > sd {
                ed -= 1;
                em = 1440;
            }
            for d in sd.max(range.0)..=ed.min(range.1) {
                let start = if d == sd { sm } else { 0 };
                let end = if d == ed { em } else { 1440 };
                push(d, start, end, false);
            }
        } else if let (Some(s), Some(en)) = (&e.start.date, &e.end.date) {
            let (Some(s), Some(en)) = (parse_date(s), parse_date(en)) else {
                continue;
            };
            for d in s.max(range.0)..en.max(s + 1).min(range.1 + 1) {
                push(d, 0, 1440, true);
            }
        }
    }
    Ok(l.next)
}

#[derive(Deserialize)]
struct MessageList {
    #[serde(default)]
    messages: Vec<MessageRef>,
}

#[derive(Deserialize)]
pub struct MessageRef {
    pub id: String,
}

pub fn parse_message_list(text: &str) -> Result<Vec<MessageRef>, NetErr> {
    Ok(parse::<MessageList>(text)?.messages)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    id: String,
    thread_id: String,
    #[serde(default)]
    label_ids: Vec<String>,
    #[serde(default)]
    payload: Payload,
}

#[derive(Deserialize, Default)]
struct Payload {
    #[serde(default)]
    headers: Vec<Header>,
}

#[derive(Deserialize)]
struct Header {
    name: String,
    value: String,
}

pub fn display_name(from: &str) -> String {
    let from = from.trim();
    let name = match from.rfind('<') {
        Some(i) => {
            let n = from[..i].trim().trim_matches('"').trim();
            if n.is_empty() {
                from[i + 1..].trim_end_matches('>').trim()
            } else {
                n
            }
        }
        None => from.trim_matches('"'),
    };
    name.replace("\\\"", "\"")
}

pub fn mail_link(thread: &str, email: &str) -> String {
    if email.is_empty() {
        format!("https://mail.google.com/mail/u/0/#all/{thread}")
    } else {
        format!(
            "https://mail.google.com/mail/?authuser={}#all/{thread}",
            pct(email)
        )
    }
}

pub fn parse_message(text: &str, email: &str) -> Result<LiveMail, NetErr> {
    let m: Message = parse(text)?;
    let header = |name: &str| {
        m.payload
            .headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case(name))
            .map(|h| h.value.trim().to_string())
            .unwrap_or_default()
    };
    let subject = header("Subject");
    Ok(LiveMail {
        from: display_name(&header("From")),
        subject: if subject.is_empty() {
            "(no subject)".into()
        } else {
            subject
        },
        link: mail_link(&m.thread_id, email),
        unread: m.label_ids.iter().any(|l| l == "UNREAD"),
        id: m.id,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    email_address: String,
}

pub fn parse_profile(text: &str) -> Result<String, NetErr> {
    Ok(parse::<Profile>(text)?.email_address)
}

pub fn calendar_list_url() -> String {
    format!("{CAL}/users/me/calendarList")
}

pub fn events_url(cal_id: &str) -> String {
    format!("{CAL}/calendars/{}/events", pct(cal_id))
}

pub fn messages_url() -> String {
    format!("{GMAIL}/messages")
}

pub fn message_url(id: &str) -> String {
    format!("{GMAIL}/messages/{}", pct(id))
}

pub fn profile_url() -> String {
    format!("{GMAIL}/profile")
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

    fn utc_plus_one(secs: i64) -> (i32, u32) {
        let s = secs + 3600;
        (
            s.div_euclid(86400) as i32,
            (s.rem_euclid(86400) / 60) as u32,
        )
    }

    #[test]
    fn auth_url_has_pkce_and_loopback() {
        let u = auth_url(
            "cid.apps.googleusercontent.com",
            "http://127.0.0.1:5555",
            "CH",
            "ST",
        );
        assert!(u.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        assert!(u.contains("client_id=cid.apps.googleusercontent.com"));
        assert!(u.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A5555"));
        assert!(u.contains("code_challenge=CH&code_challenge_method=S256"));
        assert!(u.contains("access_type=offline"));
        assert!(u.contains("gmail.readonly"));
        assert!(u.contains("calendar.readonly"));
        assert!(!u.contains("gmail.modify"));
    }

    #[test]
    fn query_params() {
        let q = "state=abc&code=4%2F0AX-y&scope=a+b";
        assert_eq!(query_param(q, "code").as_deref(), Some("4/0AX-y"));
        assert_eq!(query_param(q, "scope").as_deref(), Some("a b"));
        assert_eq!(query_param(q, "error"), None);
    }

    #[test]
    fn calendar_list() {
        let (cals, next) = parse_calendar_list(&fixture("calendar_list.json")).unwrap();
        assert_eq!(next, None);
        let ids: Vec<&str> = cals.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["primary@example.com", "work@example.com"]);
        assert_eq!(cals[0].color, 0x039be5);
        assert_eq!(cals[1].color, 0x123456);
    }

    #[test]
    fn events() {
        let day = days_from_civil(2026, 12, 10);
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let next = parse_events(
            &fixture("events.json"),
            0x039be5,
            (day - 1, day + 7),
            "me@example.com",
            &utc_plus_one,
            &mut seen,
            &mut out,
        )
        .unwrap();
        assert_eq!(next.as_deref(), Some("page2"));
        let titles: Vec<&str> = out.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Standup",
                "Offsite",
                "Offsite",
                "(No title)",
                "Late call",
                "Late call",
                "Zoom review"
            ]
        );
        let standup = &out[0];
        assert_eq!(
            (standup.day, standup.start, standup.end),
            (day, 9 * 60 + 30, 9 * 60 + 45)
        );
        assert_eq!(
            standup.meet.as_deref(),
            Some("https://meet.google.com/aaa-bbbb-ccc")
        );
        assert_eq!(standup.color, 0x039be5);
        assert_eq!(
            standup.link.as_deref(),
            Some("https://www.google.com/calendar/event?eid=abc&authuser=me%40example.com")
        );
        assert!(out[1].all_day && out[2].all_day);
        assert_eq!((out[1].day, out[2].day), (day, day + 1));
        assert_eq!(out[3].color, 0xd50000);
        assert_eq!((out[4].day, out[4].start, out[4].end), (day, 23 * 60, 1440));
        assert_eq!((out[5].day, out[5].start, out[5].end), (day + 1, 0, 30));
        assert_eq!(
            out[6].meet.as_deref(),
            Some("https://us02web.zoom.us/j/123456?pwd=xyz")
        );

        let mut again = Vec::new();
        parse_events(
            &fixture("events.json"),
            0,
            (day - 1, day + 7),
            "",
            &utc_plus_one,
            &mut seen,
            &mut again,
        )
        .unwrap();
        assert_eq!(again.len(), 1, "duplicates across calendars are dropped");
    }

    #[test]
    fn gmail() {
        let ids = parse_message_list(&fixture("gmail_list.json")).unwrap();
        assert_eq!(ids.len(), 2);
        assert!(parse_message_list("{\"resultSizeEstimate\":0}")
            .unwrap()
            .is_empty());
        let m = parse_message(&fixture("gmail_message.json"), "me@example.com").unwrap();
        assert_eq!(m.from, "Ana Example");
        assert_eq!(m.subject, "Contract, last version");
        assert_eq!(m.id, "18c0ffee00000001");
        assert!(m.unread);
        let read = fixture("gmail_message.json").replace("\"UNREAD\", ", "");
        assert!(!parse_message(&read, "").unwrap().unread);
        assert_eq!(
            m.link,
            "https://mail.google.com/mail/?authuser=me%40example.com#all/18c0ffee000000aa"
        );
        assert_eq!(
            parse_profile("{\"emailAddress\":\"me@example.com\"}").unwrap(),
            "me@example.com"
        );
    }

    #[test]
    fn senders() {
        assert_eq!(display_name("\"Rivera, Alex\" <m@x.com>"), "Rivera, Alex");
        assert_eq!(display_name("<m@x.com>"), "m@x.com");
        assert_eq!(display_name("m@x.com"), "m@x.com");
    }

    #[test]
    fn colors() {
        assert_eq!(calendar_color("#9fe1e7"), 0x039be5);
        assert_eq!(calendar_color("#abcdef"), 0xabcdef);
        assert_eq!(event_color("11"), Some(0xd50000));
        assert_eq!(event_color("0"), None);
        assert_eq!(event_color("12"), None);
    }

    #[test]
    fn meeting_urls() {
        assert_eq!(
            find_meeting_url("Join: <a href=\"https://teams.microsoft.com/l/meetup-join/x\">"),
            Some("https://teams.microsoft.com/l/meetup-join/x".into())
        );
        assert_eq!(find_meeting_url("see https://example.com/doc."), None);
    }
}
