use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::data::{parse_date, parse_rfc3339, EventMeta, LiveEvent, LiveMail, MailDetail};
use crate::net::{call, parse, Body, NetErr};
use crate::secure::{b64url, b64url_decode, pct, pct_decode, pkce_challenge, random};
use crate::sys::log;

pub const SCOPES: &str = "https://www.googleapis.com/auth/calendar.calendarlist.readonly https://www.googleapis.com/auth/calendar.events https://www.googleapis.com/auth/gmail.modify";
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
#[serde(rename_all = "camelCase")]
struct CalItem {
    id: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    summary_override: Option<String>,
    #[serde(default)]
    access_role: String,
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
    pub name: String,
    pub writable: bool,
    pub primary: bool,
}

pub fn parse_calendar_list(text: &str) -> Result<(Vec<Calendar>, Option<String>), NetErr> {
    let l: CalList = parse(text)?;
    let cals = l
        .items
        .into_iter()
        .filter(|c| (c.selected || c.primary) && !c.hidden)
        .map(|c| Calendar {
            color: calendar_color(&c.background),
            name: c
                .summary_override
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(c.summary),
            writable: c.access_role == "owner" || c.access_role == "writer",
            primary: c.primary,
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
    id: Option<String>,
    recurring_event_id: Option<String>,
    organizer: Option<Person>,
    guests_can_modify: bool,
    recurrence: Vec<String>,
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
    time_zone: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Person {
    email: Option<String>,
    display_name: Option<String>,
    #[serde(rename = "self")]
    is_self: bool,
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
    organizer: bool,
    resource: bool,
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

pub struct Ctx<'a> {
    pub cal: &'a str,
    pub cal_color: u32,
    pub range: (i32, i32),
    pub email: &'a str,
    pub to_local: &'a dyn Fn(i64) -> (i32, u32),
}

pub fn strip_html(s: &str) -> String {
    if !s.contains('<') && !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some(j) = rest[i..].find('>') else {
            rest = &rest[i..];
            break;
        };
        let tag = rest[i + 1..i + j]
            .trim_start_matches('/')
            .to_ascii_lowercase();
        let block = ["br", "p", "div", "li"].iter().any(|t| tag.starts_with(t));
        if block && !out.ends_with('\n') && !out.is_empty() {
            out.push('\n');
        }
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    out.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .trim()
        .to_string()
}

fn lock_owner(e: &Ev) -> (Option<String>, usize) {
    let guests = e
        .attendees
        .iter()
        .filter(|a| !a.organizer && !a.resource)
        .count();
    let Some(o) = &e.organizer else {
        return (None, guests);
    };
    if o.is_self || e.guests_can_modify || e.attendees.is_empty() {
        return (None, guests);
    }
    let name = o
        .display_name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .or_else(|| o.email.clone())
        .unwrap_or_else(|| "Someone else".into());
    (Some(name), guests)
}

fn push_event(e: &Ev, ctx: &Ctx, seen: &mut HashSet<(String, i32, u32)>, out: &mut Vec<LiveEvent>) {
    if e.status.as_deref() == Some("cancelled")
        || e.event_type.as_deref() == Some("workingLocation")
        || e.attendees
            .iter()
            .any(|a| a.is_self && a.response_status.as_deref() == Some("declined"))
    {
        return;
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
        .unwrap_or(ctx.cal_color);
    let meet = join_link(e);
    let link = e.html_link.as_deref().map(|l| with_authuser(l, ctx.email));
    let uid = e.ical_uid.clone().unwrap_or_default();
    let (organizer, guests) = lock_owner(e);
    let mut meta = EventMeta {
        id: e.id.clone().unwrap_or_default(),
        cal: ctx.cal.to_string(),
        recurring: e.recurring_event_id.clone(),
        organizer,
        guests,
        location: e.location.clone().unwrap_or_default(),
        notes: e.description.as_deref().map(strip_html).unwrap_or_default(),
        tz: e.start.time_zone.clone(),
        from: (0, 0),
        to: (0, 0),
    };
    let range = ctx.range;
    let mut push = |day: i32, start: u32, end: u32, all_day: bool, meta: &EventMeta| {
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
            meta: (!meta.id.is_empty()).then(|| meta.clone()),
        });
    };
    if let (Some(s), Some(en)) = (&e.start.date_time, &e.end.date_time) {
        let (Some(s), Some(en)) = (parse_rfc3339(s), parse_rfc3339(en)) else {
            return;
        };
        let (sd, sm) = (ctx.to_local)(s);
        let (raw_ed, raw_em) = (ctx.to_local)(en.max(s));
        meta.from = (sd, sm);
        meta.to = (raw_ed, raw_em);
        let (mut ed, mut em) = (raw_ed, raw_em);
        if em == 0 && ed > sd {
            ed -= 1;
            em = 1440;
        }
        for d in sd.max(range.0)..=ed.min(range.1) {
            let start = if d == sd { sm } else { 0 };
            let end = if d == ed { em } else { 1440 };
            push(d, start, end, false, &meta);
        }
    } else if let (Some(s), Some(en)) = (&e.start.date, &e.end.date) {
        let (Some(s), Some(en)) = (parse_date(s), parse_date(en)) else {
            return;
        };
        meta.from = (s, 0);
        meta.to = (en.max(s + 1), 0);
        for d in s.max(range.0)..en.max(s + 1).min(range.1 + 1) {
            push(d, 0, 1440, true, &meta);
        }
    }
}

pub fn parse_events(
    text: &str,
    ctx: &Ctx,
    seen: &mut HashSet<(String, i32, u32)>,
    out: &mut Vec<LiveEvent>,
) -> Result<Option<String>, NetErr> {
    let l: EventList = parse(text)?;
    for e in &l.items {
        push_event(e, ctx, seen, out);
    }
    Ok(l.next)
}

pub fn parse_event(text: &str, ctx: &Ctx) -> Result<Vec<LiveEvent>, NetErr> {
    let e: Ev = parse(text)?;
    let mut out = Vec::new();
    push_event(&e, ctx, &mut HashSet::new(), &mut out);
    Ok(out)
}

const DAY_CODES: [(&str, &str); 7] = [
    ("MO", "Monday"),
    ("TU", "Tuesday"),
    ("WE", "Wednesday"),
    ("TH", "Thursday"),
    ("FR", "Friday"),
    ("SA", "Saturday"),
    ("SU", "Sunday"),
];

pub fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [a] => a.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

pub fn describe_rrule(rule: &str) -> Option<String> {
    let body = rule.strip_prefix("RRULE:").unwrap_or(rule);
    let mut freq = "";
    let mut interval = 1u32;
    let mut days: Vec<&str> = Vec::new();
    for part in body.split(';') {
        let (k, v) = part.split_once('=')?;
        match k {
            "FREQ" => freq = v,
            "INTERVAL" => interval = v.parse().unwrap_or(1).max(1),
            "BYDAY" => days = v.split(',').collect(),
            _ => {}
        }
    }
    let unit = |one: &str, many: &str| {
        if interval == 1 {
            format!("every {one}")
        } else {
            format!("every {interval} {many}")
        }
    };
    Some(match freq {
        "DAILY" => unit("day", "days"),
        "WEEKLY" => {
            let names: Vec<String> = days
                .iter()
                .filter_map(|d| DAY_CODES.iter().find(|(c, _)| d.ends_with(c)))
                .map(|(_, n)| n.to_string())
                .collect();
            let weekdays =
                names.len() == 5 && !days.iter().any(|d| d.ends_with("SA") || d.ends_with("SU"));
            if weekdays && interval == 1 {
                "every weekday".into()
            } else if names.is_empty() {
                unit("week", "weeks")
            } else if interval == 1 {
                format!("every {}", and_list(&names))
            } else {
                format!("every {interval} weeks on {}", and_list(&names))
            }
        }
        "MONTHLY" => unit("month", "months"),
        "YEARLY" => unit("year", "years"),
        _ => return None,
    })
}

pub fn parse_rule(text: &str) -> Option<String> {
    let e: Ev = parse(text).ok()?;
    e.recurrence
        .iter()
        .find(|r| r.starts_with("RRULE:"))
        .and_then(|r| describe_rrule(r))
}

pub fn event_url(cal_id: &str, id: &str) -> String {
    format!("{}/{}", events_url(cal_id), pct(id))
}

pub fn move_url(cal_id: &str, id: &str) -> String {
    format!("{}/move", event_url(cal_id, id))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteErr {
    Offline,
    Scope,
    Reconnect,
    Api,
}

pub fn write_err(e: &NetErr) -> WriteErr {
    match e {
        NetErr::Transport(_) => WriteErr::Offline,
        NetErr::Status(401, _) => WriteErr::Reconnect,
        NetErr::Status(403, body)
            if body.contains("insufficient") || body.contains("INSUFFICIENT") =>
        {
            WriteErr::Scope
        }
        _ => WriteErr::Api,
    }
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
    internal_date: Option<String>,
    #[serde(default)]
    payload: Payload,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Payload {
    #[serde(default)]
    headers: Vec<Header>,
    #[serde(default)]
    mime_type: String,
    #[serde(default)]
    body: PartBody,
    #[serde(default)]
    parts: Vec<Payload>,
}

#[derive(Deserialize, Default)]
struct PartBody {
    #[serde(default)]
    data: Option<String>,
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

fn collect_parts(p: &Payload, out: &mut Vec<(String, String)>) {
    if let Some(decoded) = p.body.data.as_deref().and_then(b64url_decode) {
        out.push((
            p.mime_type.clone(),
            String::from_utf8_lossy(&decoded).into_owned(),
        ));
    }
    for c in &p.parts {
        collect_parts(c, out);
    }
}

fn entity(s: &str) -> Option<char> {
    match s {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        "hellip" => Some('…'),
        "mdash" => Some('–'),
        "ndash" => Some('–'),
        "rsquo" | "lsquo" => Some('\''),
        "ldquo" | "rdquo" => Some('"'),
        _ => {
            let n = s.strip_prefix("#")?;
            let code = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

pub fn html_to_text(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut i = 0;
    while i < html.len() {
        let rest = &lower[i..];
        if rest.starts_with("<!--") {
            i += lower[i..].find("-->").map_or(lower.len() - i, |e| e + 3);
            continue;
        }
        if rest.starts_with("<script") || rest.starts_with("<style") {
            let close = if rest.starts_with("<script") {
                "</script>"
            } else {
                "</style>"
            };
            i += lower[i..]
                .find(close)
                .map_or(lower.len() - i, |e| e + close.len());
            continue;
        }
        if rest.starts_with('<') {
            let tag = lower[i + 1..]
                .split(|c: char| c == '>' || c.is_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_string();
            i += rest.find('>').map_or(rest.len(), |e| e + 1);
            if matches!(
                tag.as_str(),
                "br" | "p" | "div" | "tr" | "li" | "h1" | "h2" | "h3" | "h4" | "blockquote" | "hr"
            ) {
                out.push('\n');
            } else if tag == "td" || tag == "th" {
                out.push(' ');
            }
            continue;
        }
        if rest.starts_with('&') {
            if let Some(len) = rest.find(';').filter(|e| *e <= 10) {
                if let Some(c) = entity(&rest[1..len]) {
                    out.push(c);
                    i += len + 1;
                    continue;
                }
            }
        }
        let c = html[i..].chars().next().unwrap_or(' ');
        out.push(c);
        i += c.len_utf8();
    }
    let mut clean = String::with_capacity(out.len());
    let mut space = false;
    let mut newlines = 0;
    for c in out.chars() {
        match c {
            '\n' => {
                newlines += 1;
                space = false;
                if newlines <= 2 {
                    clean.push('\n');
                }
            }
            '\r' | '\t' => space = true,
            c if c.is_whitespace() => space = true,
            c => {
                if space && !clean.is_empty() && !clean.ends_with('\n') {
                    clean.push(' ');
                }
                space = false;
                newlines = 0;
                clean.push(c);
            }
        }
    }
    clean
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

pub fn parse_detail(
    text: &str,
    email: &str,
    to_local: &dyn Fn(i64) -> (i32, u32),
) -> Result<MailDetail, NetErr> {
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
    let mut parts = Vec::new();
    collect_parts(&m.payload, &mut parts);
    let plain = parts
        .iter()
        .find(|(t, b)| t.starts_with("text/plain") && !b.trim().is_empty())
        .map(|(_, b)| b.trim().to_string());
    let body = plain.unwrap_or_else(|| {
        parts
            .iter()
            .find(|(t, b)| t.starts_with("text/html") && !b.trim().is_empty())
            .map(|(_, b)| html_to_text(b))
            .unwrap_or_default()
    });
    let date = m
        .internal_date
        .as_deref()
        .and_then(|d| d.parse::<i64>().ok())
        .map(|ms| {
            let (day, min) = to_local(ms / 1000);
            format!("{}, {}", crate::data::day_label(day), crate::data::hm(min))
        })
        .unwrap_or_else(|| header("Date"));
    Ok(MailDetail {
        from: display_name(&header("From")),
        subject: if subject.is_empty() {
            "(no subject)".into()
        } else {
            subject
        },
        date,
        body: body.chars().take(20_000).collect(),
        link: mail_link(&m.thread_id, email),
    })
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

pub fn archive_url(id: &str) -> String {
    format!("{}/modify", message_url(id))
}

pub fn archive_body() -> serde_json::Value {
    serde_json::json!({ "removeLabelIds": ["INBOX"] })
}

pub fn archive_message(agent: &ureq::Agent, token: &str, id: &str) -> Result<(), NetErr> {
    let req = agent
        .post(&archive_url(id))
        .set("Authorization", &format!("Bearer {token}"));
    call(req, Some(Body::Json(archive_body()))).map(|_| ())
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
        assert!(u.contains("gmail.modify"));
        assert!(u.contains("calendar.events"));
        assert!(u.contains("calendar.calendarlist.readonly"));
        assert!(!u.contains("auth%2Fcalendar+") && !u.contains("auth%2Fcalendar%20"));
        assert!(
            !u.contains("gmail.readonly"),
            "gmail.readonly cannot archive: the modify call needs gmail.modify"
        );
    }

    #[test]
    fn archive_request_is_a_label_change() {
        assert_eq!(
            archive_url("18c0ffee00000001"),
            "https://gmail.googleapis.com/gmail/v1/users/me/messages/18c0ffee00000001/modify"
        );
        assert_eq!(
            archive_body(),
            serde_json::json!({ "removeLabelIds": ["INBOX"] })
        );
    }

    #[test]
    fn message_detail_prefers_the_plain_part() {
        let to_local = |s: i64| {
            assert!(s > 0, "the parser feeds seconds, not milliseconds");
            (days_from_civil(2026, 12, 9), 18 * 60 + 2)
        };
        let d = parse_detail(
            &fixture("gmail_message_full.json"),
            "me@example.com",
            &to_local,
        )
        .unwrap();
        assert_eq!(d.from, "Ana Example");
        assert_eq!(d.subject, "Contract, last version");
        assert!(d.body.starts_with("Hi Daniele,"));
        assert!(d.body.contains("https://example.com/contract"));
        assert!(!d.body.contains("Html only"));
        assert_eq!(d.date, "Wednesday, December 9, 18:02");
        assert_eq!(
            d.link,
            "https://mail.google.com/mail/?authuser=me%40example.com#all/18c0ffee000000aa"
        );
    }

    #[test]
    fn message_detail_falls_back_to_html() {
        let to_local = |s: i64| {
            assert!(s > 0, "the parser feeds seconds, not milliseconds");
            (days_from_civil(2026, 12, 9), 18 * 60 + 2)
        };
        let d = parse_detail(&fixture("gmail_message_html.json"), "", &to_local).unwrap();
        assert_eq!(d.from, "Rivera, Alex");
        assert!(d.body.contains("Hi Daniele,"), "got {:?}", d.body);
        assert!(
            d.body.contains("HTML body & it has a link"),
            "got {:?}",
            d.body
        );
        assert!(d.body.contains("Bye <Ana>"));
        assert!(!d.body.contains("var x") && !d.body.contains("color:red"));
        assert!(d.body.contains("https://example.com/doc"));
    }

    #[test]
    fn html_bodies_become_readable_text() {
        assert_eq!(html_to_text("<p>a</p><p>b</p>"), "a\nb");
        assert_eq!(html_to_text("a<br>b"), "a\nb");
        assert_eq!(html_to_text("<p>x &amp; y</p>"), "x & y");
        assert_eq!(html_to_text("<p>&#65;&#x42;&hellip;</p>"), "AB…");
        assert_eq!(html_to_text("<div>a   b\n\n\nc</div>"), "a b\n\nc");
        assert!(html_to_text("<script>hide()</script>shown").contains("shown"));
        assert!(!html_to_text("<script>hide()</script>shown").contains("hide"));
        assert_eq!(html_to_text("<!-- c --><p>z</p>"), "z");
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
        assert!(cals[0].writable && cals[0].primary);
        assert!(!cals[1].writable);
        assert_eq!(cals[1].name, "Work");
    }

    #[test]
    fn events() {
        let day = days_from_civil(2026, 12, 10);
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let ctx = Ctx {
            cal: "primary@example.com",
            cal_color: 0x039be5,
            range: (day - 1, day + 7),
            email: "me@example.com",
            to_local: &utc_plus_one,
        };
        let next = parse_events(&fixture("events.json"), &ctx, &mut seen, &mut out).unwrap();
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
        let ctx2 = Ctx {
            cal: "x",
            cal_color: 0,
            range: (day - 1, day + 7),
            email: "",
            to_local: &utc_plus_one,
        };
        parse_events(&fixture("events.json"), &ctx2, &mut seen, &mut again).unwrap();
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
    fn single_event_metadata() {
        let day = days_from_civil(2026, 12, 11);
        let ctx = Ctx {
            cal: "primary@example.com",
            cal_color: 0x039be5,
            range: (day - 1, day + 7),
            email: "",
            to_local: &utc_plus_one,
        };
        let json = r#"{"id":"abc_20261211T100000Z","recurringEventId":"abc","summary":"Team standup",
            "start":{"dateTime":"2026-12-11T10:00:00Z","timeZone":"Europe/Madrid"},
            "end":{"dateTime":"2026-12-11T10:15:00Z"},
            "organizer":{"email":"alex@x.com","displayName":"Alex Rivera"},
            "attendees":[{"email":"alex@x.com","organizer":true},{"email":"me@x.com","self":true},
              {"email":"b@x.com"},{"email":"room@x.com","resource":true}],
            "location":"Room 1","description":"Line one<br>Line &amp; two"}"#;
        let out = parse_event(json, &ctx).unwrap();
        assert_eq!(out.len(), 1);
        let m = out[0].meta.as_ref().unwrap();
        assert_eq!(m.id, "abc_20261211T100000Z");
        assert_eq!(m.recurring.as_deref(), Some("abc"));
        assert_eq!(m.organizer.as_deref(), Some("Alex Rivera"));
        assert_eq!(m.guests, 2);
        assert_eq!(m.notes, "Line one\nLine & two");
        assert_eq!(m.tz.as_deref(), Some("Europe/Madrid"));
        assert_eq!((m.from, m.to), ((day, 660), (day, 675)));

        let mine = json.replace(
            "\"organizer\":{\"email\":\"alex@x.com\",\"displayName\":\"Alex Rivera\"}",
            "\"organizer\":{\"self\":true}",
        );
        assert_eq!(
            parse_event(&mine, &ctx).unwrap()[0]
                .meta
                .as_ref()
                .unwrap()
                .organizer,
            None
        );

        let all_day = r#"{"id":"v","summary":"VAT","start":{"date":"2026-12-11"},"end":{"date":"2026-12-13"}}"#;
        let out = parse_event(all_day, &ctx).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].meta.as_ref().unwrap().to, (day + 2, 0));
    }

    #[test]
    fn rrules() {
        assert_eq!(
            describe_rrule("RRULE:FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR").as_deref(),
            Some("every weekday")
        );
        assert_eq!(
            describe_rrule("RRULE:FREQ=WEEKLY;BYDAY=TU,TH").as_deref(),
            Some("every Tuesday and Thursday")
        );
        assert_eq!(
            describe_rrule("RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO").as_deref(),
            Some("every 2 weeks on Monday")
        );
        assert_eq!(
            describe_rrule("RRULE:FREQ=DAILY").as_deref(),
            Some("every day")
        );
        assert_eq!(
            describe_rrule("RRULE:FREQ=MONTHLY;BYMONTHDAY=3").as_deref(),
            Some("every month")
        );
        assert_eq!(describe_rrule("RRULE:FREQ=SECONDLY"), None);
        assert_eq!(
            parse_rule(r#"{"recurrence":["EXDATE:x","RRULE:FREQ=YEARLY"]}"#).as_deref(),
            Some("every year")
        );
    }

    #[test]
    fn write_errors() {
        assert_eq!(
            write_err(&NetErr::Transport("dns".into())),
            WriteErr::Offline
        );
        assert_eq!(
            write_err(&NetErr::Status(401, String::new())),
            WriteErr::Reconnect
        );
        assert_eq!(
            write_err(&NetErr::Status(
                403,
                "ACCESS_TOKEN_SCOPE_INSUFFICIENT".into()
            )),
            WriteErr::Scope
        );
        assert_eq!(
            write_err(&NetErr::Status(403, "forbiddenForNonOrganizer".into())),
            WriteErr::Api
        );
        assert_eq!(
            write_err(&NetErr::Status(500, String::new())),
            WriteErr::Api
        );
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

#[cfg(test)]
mod live {
    use super::*;
    use crate::secure::read_protected;

    fn labels(agent: &ureq::Agent, token: &str, id: &str) -> (u16, Vec<String>) {
        let req = agent
            .get(&message_url(id))
            .query("format", "minimal")
            .set("Authorization", &format!("Bearer {token}"));
        let text = call(req, None).expect("labels request");
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        (
            200,
            v["labelIds"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l.as_str().unwrap().to_string())
                .collect(),
        )
    }

    #[test]
    #[ignore]
    fn live_archive_roundtrip() {
        let cfg = crate::config::load();
        let Some((cid, secret)) = cfg.google() else {
            panic!("no google client in the local config");
        };
        let path = crate::sys::app_dir().join("google.token");
        let rt = read_protected(&path).and_then(|b| String::from_utf8(b).ok());
        let Some(rt) = rt else {
            panic!("no google token: connect Google in the tray menu first");
        };
        let agent = crate::net::agent();
        let access = match refresh(&agent, cid, secret, &rt) {
            Ok(a) => a,
            Err(_) => panic!("token refresh failed"),
        };
        let token = access.token;

        let list = call(
            agent
                .get(&messages_url())
                .query("q", MAIL_QUERY)
                .query("maxResults", "1")
                .set("Authorization", &format!("Bearer {token}")),
            None,
        )
        .expect("inbox list");
        let ids = parse_message_list(&list).unwrap();
        let id = ids.first().expect("an inbox message").id.clone();

        let (_, before) = labels(&agent, &token, &id);
        println!("message {id} labels before: {before:?}");

        match archive_message(&agent, &token, &id) {
            Ok(()) => println!("POST {} -> 200 OK", archive_url(&id)),
            Err(NetErr::Status(code, body)) => {
                println!("POST {} -> HTTP {code}", archive_url(&id));
                println!("body: {body}");
                panic!("archive failed with HTTP {code}");
            }
            Err(e) => panic!("archive failed: {e}"),
        }
        let (_, after) = labels(&agent, &token, &id);
        println!("message {id} labels after: {after:?}");
        assert!(
            !after.iter().any(|l| l == "INBOX"),
            "the message is still in the inbox"
        );

        let restore = serde_json::json!({ "addLabelIds": ["INBOX"] });
        let req = agent
            .post(&archive_url(&id))
            .set("Authorization", &format!("Bearer {token}"));
        match call(req, Some(Body::Json(restore))) {
            Ok(_) => println!("restored: POST {} -> 200 OK", archive_url(&id)),
            Err(NetErr::Status(code, body)) => println!("restore failed: HTTP {code} {body}"),
            Err(e) => println!("restore failed: {e}"),
        }
        let (_, back) = labels(&agent, &token, &id);
        println!("message {id} labels after restore: {back:?}");
    }

    #[test]
    #[ignore]
    fn live_connect_scope() {
        let cfg = crate::config::load();
        let Some((cid, secret)) = cfg.google() else {
            panic!("no google client in the local config");
        };
        let agent = crate::net::agent();
        let url_file = std::env::temp_dir().join("glance_auth_url.txt");
        let rt = connect(&agent, cid, secret, |url| {
            std::fs::write(&url_file, url).unwrap();
            println!("consent url ready");
        })
        .expect("connect returned an error");
        println!("refresh token received: {} chars", rt.len());
        let path = crate::sys::app_dir().join("google.token");
        assert!(
            crate::secure::write_protected(&path, rt.as_bytes()),
            "could not save the token"
        );
        println!("token saved to {}", path.display());
    }
}
