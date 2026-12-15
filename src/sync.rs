use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::config::{self, Config};
use crate::data::{self, local_midnight_utc, utc_to_local, CalInfo, LiveTask, Snapshot};
use crate::google::{self, Access, RefreshErr, WriteErr};
use crate::net::{call, Body, NetErr};
use crate::secure::{read_protected, write_protected};
use crate::sys::{app_dir, log, open_url};
use crate::todoist;
use crate::week_live::{Created, LiveMethod, LiveOp};

pub const WM_DATA: u32 = WM_APP + 2;
pub const WM_REPLY: u32 = WM_APP + 4;
const REFRESH_EVERY: Duration = Duration::from_secs(5 * 60);
const STALE_AFTER: Duration = Duration::from_secs(90);
const MAIL_COUNT: &str = "5";
const MAX_DISMISSED: usize = 200;

pub const NOTE_TODOIST_MISSING: &str = "Add todoist_token to config.toml.";
pub const NOTE_TODOIST_REJECTED: &str = "Todoist token rejected. Check config.toml.";
pub const NOTE_GOOGLE_KEYS: &str = "Add Google keys to config.toml.";
pub const NOTE_GOOGLE_CONNECT: &str = "Not connected. Tray menu > Connect Google.";
pub const NOTE_GOOGLE_EXPIRED: &str = "Google access expired. Tray menu > Reconnect Google.";
pub const NOTE_GOOGLE_BAD_KEYS: &str = "Google keys rejected. Check config.toml.";
pub const NOTE_GMAIL_DENIED: &str = "No Gmail access. Tray menu > Reconnect Google.";

pub enum Cmd {
    Opened,
    Focus(i32),
    Close(String),
    Add {
        title: String,
        day: i32,
        priority: u8,
    },
    Archive(String),
    OpenMail(String),
    Connect,
    Connected(Result<String, String>),
    Save(EventWrite),
    Delete {
        seq: u64,
        cal: String,
        id: String,
    },
    Rule {
        seq: u64,
        cal: String,
        id: String,
    },
    Live {
        batch: u64,
        ops: Vec<LiveOp>,
    },
}

pub struct EventWrite {
    pub seq: u64,
    pub id: Option<String>,
    pub cal: String,
    pub from_cal: Option<String>,
    pub body: serde_json::Value,
}

#[derive(Debug, PartialEq)]
pub enum Reply {
    Saved {
        seq: u64,
        day: i32,
    },
    Deleted {
        seq: u64,
    },
    Failed {
        seq: u64,
        err: WriteErr,
    },
    Rule {
        seq: u64,
        text: String,
    },
    Week {
        batch: u64,
        result: Result<Vec<Created>, WriteErr>,
    },
    Archived {
        id: String,
    },
    ArchiveFailed {
        id: String,
        err: WriteErr,
    },
    Mail {
        id: String,
        detail: data::MailDetail,
    },
    MailFailed {
        id: String,
        err: WriteErr,
    },
}

pub struct Handle {
    tx: Sender<Cmd>,
    pub out: Arc<Mutex<Option<Snapshot>>>,
    replies: Arc<Mutex<Vec<Reply>>>,
}

impl Handle {
    /// Mock mode handle: no worker thread, no config, no Google; commands are
    /// dropped and no snapshot/reply is ever returned.
    pub fn mock() -> Handle {
        let (tx, rx) = channel();
        drop(rx);
        Handle {
            tx,
            out: Arc::new(Mutex::new(None)),
            replies: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }

    pub fn take(&self) -> Option<Snapshot> {
        self.out.lock().ok()?.take()
    }

    pub fn replies(&self) -> Vec<Reply> {
        self.replies
            .lock()
            .map(|mut r| std::mem::take(&mut *r))
            .unwrap_or_default()
    }
}

fn token_path() -> PathBuf {
    app_dir().join("google.token")
}

fn log_net_failed(what: &str, id: &str, e: &NetErr) {
    match e {
        NetErr::Status(code, body) => {
            let body: String = body.chars().take(600).collect();
            log(&format!(
                "{what} failed: HTTP {code} message {id} body={body}"
            ));
        }
        other => log(&format!("{what} failed: {other} message {id}")),
    }
}

fn cache_path() -> PathBuf {
    app_dir().join("cache.bin")
}

pub struct Flags {
    pub connected: bool,
    pub revoked: bool,
    pub bad_client: bool,
    pub todoist_rejected: bool,
}

pub fn notes(cfg: &Config, f: &Flags) -> (Option<&'static str>, Option<&'static str>) {
    let todoist = if cfg.todoist().is_none() {
        Some(NOTE_TODOIST_MISSING)
    } else if f.todoist_rejected {
        Some(NOTE_TODOIST_REJECTED)
    } else {
        None
    };
    let google = if cfg.google().is_none() {
        Some(NOTE_GOOGLE_KEYS)
    } else if f.bad_client {
        Some(NOTE_GOOGLE_BAD_KEYS)
    } else if f.revoked {
        Some(NOTE_GOOGLE_EXPIRED)
    } else if !f.connected {
        Some(NOTE_GOOGLE_CONNECT)
    } else {
        None
    };
    (google, todoist)
}

struct Worker {
    hwnd: isize,
    out: Arc<Mutex<Option<Snapshot>>>,
    replies: Arc<Mutex<Vec<Reply>>>,
    tx: Sender<Cmd>,
    agent: ureq::Agent,
    cfg: Config,
    cfg_mtime: Option<SystemTime>,
    snap: Snapshot,
    refresh_token: Option<String>,
    access: Option<Access>,
    revoked: bool,
    bad_client: bool,
    todoist_rejected: bool,
    last: Option<Instant>,
    focus: i32,
    connecting: bool,
    local_id: u32,
}

pub fn start(hwnd: HWND) -> Handle {
    let (tx, rx) = channel();
    let out = Arc::new(Mutex::new(None));
    let replies = Arc::new(Mutex::new(Vec::new()));
    let mut w = Worker {
        hwnd: hwnd.0 as isize,
        out: out.clone(),
        replies: replies.clone(),
        tx: tx.clone(),
        agent: crate::net::agent(),
        cfg: Config::default(),
        cfg_mtime: None,
        snap: Snapshot::default(),
        refresh_token: None,
        access: None,
        revoked: false,
        bad_client: false,
        todoist_rejected: false,
        last: None,
        focus: data::now().0,
        connecting: false,
        local_id: 0,
    };
    let _ = std::thread::Builder::new()
        .name("glance-sync".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            w.boot();
            loop {
                let wait = w.last.map_or(Duration::ZERO, |t| {
                    REFRESH_EVERY.saturating_sub(t.elapsed())
                });
                match rx.recv_timeout(wait) {
                    Ok(cmd) => w.handle(cmd),
                    Err(RecvTimeoutError::Timeout) => w.refresh(),
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
    Handle { tx, out, replies }
}

impl Worker {
    fn boot(&mut self) {
        if let Some(s) =
            read_protected(&cache_path()).and_then(|b| serde_json::from_slice::<Snapshot>(&b).ok())
        {
            self.snap = s;
            log("cache loaded");
        }
        self.refresh_token = read_protected(&token_path())
            .and_then(|b| String::from_utf8(b).ok())
            .filter(|t| !t.is_empty());
        self.reload_config();
        self.publish();
    }

    fn reload_config(&mut self) -> bool {
        let m = config::mtime();
        if m.is_some() && m == self.cfg_mtime {
            return false;
        }
        let cfg = config::load();
        self.cfg_mtime = config::mtime();
        if cfg == self.cfg {
            return false;
        }
        if cfg.google() != self.cfg.google() {
            self.access = None;
            self.revoked = false;
            self.bad_client = false;
        }
        if cfg.todoist() != self.cfg.todoist() {
            self.todoist_rejected = false;
            self.snap.tasks_loaded = false;
        }
        self.cfg = cfg;
        self.apply_status();
        true
    }

    fn apply_status(&mut self) {
        let connected = self.refresh_token.is_some();
        let flags = Flags {
            connected,
            revoked: self.revoked,
            bad_client: self.bad_client,
            todoist_rejected: self.todoist_rejected,
        };
        let (g, t) = notes(&self.cfg, &flags);
        self.snap.mock = self.cfg.is_empty();
        self.snap.google_connected = connected;
        self.snap.google_note = g.map(String::from);
        self.snap.todoist_note = t.map(String::from);
    }

    fn publish(&mut self) {
        self.apply_status();
        if let Ok(mut o) = self.out.lock() {
            *o = Some(self.snap.clone());
        }
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd as *mut _)),
                WM_DATA,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    fn save_cache(&self) {
        if self.snap.mock {
            return;
        }
        if let Ok(b) = serde_json::to_vec(&self.snap) {
            if !write_protected(&cache_path(), &b) {
                log("cache write failed");
            }
        }
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Opened => {
                let stale = self.last.is_none_or(|t| t.elapsed() >= STALE_AFTER);
                if self.reload_config() || stale {
                    self.refresh();
                }
            }
            Cmd::Focus(day) => {
                let today = data::now().0;
                self.focus = day.clamp(today - 90, today + 90);
                if self.google_ready() {
                    self.refresh_calendar();
                    self.publish();
                }
            }
            Cmd::Close(id) => self.close_task(id),
            Cmd::Add {
                title,
                day,
                priority,
            } => self.add_task(title, day, priority),
            Cmd::Archive(id) => self.archive_mail(id),
            Cmd::OpenMail(id) => self.open_mail(id),
            Cmd::Connect => self.connect(),
            Cmd::Connected(Ok(rt)) => {
                self.connecting = false;
                if !write_protected(&token_path(), rt.as_bytes()) {
                    log("google token could not be saved");
                }
                self.refresh_token = Some(rt);
                self.access = None;
                self.revoked = false;
                self.bad_client = false;
                self.snap.mail_note = None;
                log("google connected");
                self.refresh();
            }
            Cmd::Connected(Err(e)) => {
                self.connecting = false;
                log(&format!("google connect failed: {e}"));
            }
            Cmd::Save(w) => {
                let seq = w.seq;
                let r = match self.save_event(w) {
                    Ok(day) => Reply::Saved { seq, day },
                    Err(e) => {
                        log(&format!("calendar save failed: {e}"));
                        Reply::Failed {
                            seq,
                            err: self.classify(&e),
                        }
                    }
                };
                self.reply(r);
            }
            Cmd::Delete { seq, cal, id } => {
                let r = match self.delete_event(&cal, &id) {
                    Ok(()) => Reply::Deleted { seq },
                    Err(e) => {
                        log(&format!("calendar delete failed: {e}"));
                        Reply::Failed {
                            seq,
                            err: self.classify(&e),
                        }
                    }
                };
                self.reply(r);
            }
            Cmd::Rule { seq, cal, id } => {
                if !self.google_ready() {
                    return;
                }
                match self.gsend("GET", &google::event_url(&cal, &id), &[], None) {
                    Ok(t) => {
                        if let Some(text) = google::parse_rule(&t) {
                            self.reply(Reply::Rule { seq, text });
                        }
                    }
                    Err(e) => log(&format!("recurrence lookup failed: {e}")),
                }
            }
            Cmd::Live { batch, ops } => {
                let (result, any) = self.run_live(&ops);
                if any {
                    self.refresh_calendar();
                    self.publish();
                    self.save_cache();
                }
                self.reply(Reply::Week { batch, result });
            }
        }
    }

    fn run_live(
        &mut self,
        ops: &[LiveOp],
    ) -> (Result<Vec<Created>, WriteErr>, bool) {
        let mut created = Vec::new();
        let mut any = false;
        for op in ops {
            let r = match op.method {
                LiveMethod::Insert => {
                    let body = op.body.clone().map(Body::Json);
                    self.gsend("POST", &google::events_url(&op.cal), &[], body)
                        .map(|text| {
                            let id = serde_json::from_str::<serde_json::Value>(&text)
                                .ok()
                                .and_then(|v| {
                                    v.get("id")
                                        .and_then(|x| x.as_str())
                                        .map(str::to_string)
                                });
                            if let Some(id) = id {
                                created.push(Created {
                                    tag: op.tag.clone(),
                                    cal: op.cal.clone(),
                                    id,
                                });
                            }
                        })
                }
                LiveMethod::Patch => {
                    let src = op.from_cal.as_deref().unwrap_or(&op.cal);
                    let id = op.id.as_deref().unwrap_or("");
                    let body = op.body.clone().map(Body::Json);
                    let mut r = self.gsend("PATCH", &google::event_url(src, id), &[], body);
                    if r.is_ok() && op.from_cal.as_deref().is_some_and(|f| f != op.cal) {
                        r = self.gsend(
                            "POST",
                            &google::move_url(src, id),
                            &[("destination", op.cal.as_str())],
                            Some(Body::Empty),
                        );
                    }
                    r.map(|_| ())
                }
                LiveMethod::Delete => {
                    let id = op.id.as_deref().unwrap_or("");
                    match self.gsend("DELETE", &google::event_url(&op.cal, id), &[], None) {
                        Ok(_) | Err(NetErr::Status(410, _)) => Ok(()),
                        Err(e) => Err(e),
                    }
                }
            };
            match r {
                Ok(()) => any = true,
                Err(e) => {
                    log(&format!("week live write failed: {e}"));
                    return (Err(self.classify(&e)), any);
                }
            }
        }
        (Ok(created), any)
    }

    fn classify(&self, e: &NetErr) -> WriteErr {
        if self.revoked || self.bad_client {
            return WriteErr::Reconnect;
        }
        google::write_err(e)
    }

    fn reply(&mut self, r: Reply) {
        if let Ok(mut q) = self.replies.lock() {
            q.push(r);
        }
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd as *mut _)),
                WM_REPLY,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    fn cal_ctx_color(&self, cal: &str) -> u32 {
        self.snap
            .calendars
            .iter()
            .find(|c| c.id == cal)
            .map_or(0x039be5, |c| c.color)
    }

    fn save_event(&mut self, w: EventWrite) -> Result<i32, NetErr> {
        if !self.google_ready() {
            return Err(NetErr::Status(401, String::new()));
        }
        let body = Some(Body::Json(w.body));
        let mut text = match &w.id {
            None => self.gsend("POST", &google::events_url(&w.cal), &[], body)?,
            Some(id) => {
                let src = w.from_cal.as_deref().unwrap_or(&w.cal).to_string();
                self.gsend("PATCH", &google::event_url(&src, id), &[], body)?
            }
        };
        if let (Some(id), Some(from)) = (&w.id, &w.from_cal) {
            if *from != w.cal {
                text = self.gsend(
                    "POST",
                    &google::move_url(from, id),
                    &[("destination", w.cal.as_str())],
                    Some(Body::Empty),
                )?;
            }
        }
        let range = self.snap.cal_range.unwrap_or((i32::MIN / 2, i32::MAX / 2));
        let email = self.snap.email.clone();
        let ctx = google::Ctx {
            cal: &w.cal,
            cal_color: self.cal_ctx_color(&w.cal),
            range,
            email: &email,
            to_local: &utc_to_local,
        };
        let fresh = google::parse_event(&text, &ctx)?;
        let day = fresh
            .first()
            .and_then(|e| e.meta.as_ref())
            .map_or(data::now().0, |m| m.from.0);
        let new_id = fresh
            .first()
            .and_then(|e| e.meta.as_ref())
            .map(|m| m.id.clone());
        let old = w.id.or(new_id);
        self.snap
            .events
            .retain(|e| e.meta.as_ref().map(|m| Some(&m.id)) != Some(old.as_ref()));
        self.snap.events.extend(fresh);
        log("calendar: event saved");
        self.publish();
        self.save_cache();
        Ok(day)
    }

    fn delete_event(&mut self, cal: &str, id: &str) -> Result<(), NetErr> {
        if !self.google_ready() {
            return Err(NetErr::Status(401, String::new()));
        }
        match self.gsend("DELETE", &google::event_url(cal, id), &[], None) {
            Ok(_) | Err(NetErr::Status(410, _)) => {}
            Err(e) => return Err(e),
        }
        self.snap
            .events
            .retain(|e| e.meta.as_ref().is_none_or(|m| m.id != id));
        log("calendar: event deleted");
        self.publish();
        self.save_cache();
        Ok(())
    }

    fn connect(&mut self) {
        self.reload_config();
        let Some((cid, secret)) = self.cfg.google() else {
            log("connect google: client id or secret missing in config.toml");
            return;
        };
        if self.connecting {
            log("connect google: already waiting for the browser");
            return;
        }
        self.connecting = true;
        let (cid, secret) = (cid.to_string(), secret.to_string());
        let agent = self.agent.clone();
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new()
            .name("glance-oauth".into())
            .spawn(move || {
                crate::sys::com_init();
                let r = google::connect(&agent, &cid, &secret, open_url);
                let _ = tx.send(Cmd::Connected(r));
            });
    }

    fn google_ready(&self) -> bool {
        self.cfg.google().is_some()
            && self.refresh_token.is_some()
            && !self.revoked
            && !self.bad_client
    }

    fn refresh(&mut self) {
        self.reload_config();
        self.last = Some(Instant::now());
        if !self.cfg.is_empty() {
            if self.cfg.todoist().is_some() {
                self.refresh_tasks();
            }
            if self.google_ready() {
                self.refresh_calendar();
            }
            if self.google_ready() {
                self.refresh_mail();
            }
        }
        self.publish();
        self.save_cache();
    }

    fn refresh_tasks(&mut self) {
        let token = self.cfg.todoist_token.clone();
        let today = data::now().0;
        let t0 = Instant::now();
        match todoist::fetch_active(&self.agent, &token) {
            Ok(mut tasks) => {
                match todoist::fetch_completed(
                    &self.agent,
                    &token,
                    &local_midnight_utc(today - 7),
                    &local_midnight_utc(today + 1),
                    &utc_to_local,
                ) {
                    Ok(done) => tasks.extend(done),
                    Err(e) => log(&format!("todoist completed tasks: {e}")),
                }
                log(&format!(
                    "todoist: {} tasks in {} ms",
                    tasks.len(),
                    t0.elapsed().as_millis()
                ));
                self.snap.tasks = tasks;
                self.snap.tasks_loaded = true;
                self.todoist_rejected = false;
            }
            Err(e @ NetErr::Status(401 | 403, _)) => {
                log(&format!("todoist rejected the token: {e}"));
                self.todoist_rejected = true;
            }
            Err(e) => log(&format!("todoist refresh failed, keeping last data: {e}")),
        }
    }

    fn access_token(&mut self) -> Result<String, NetErr> {
        if let Some(a) = self.access.as_ref().filter(|a| a.expires > Instant::now()) {
            return Ok(a.token.clone());
        }
        let (Some((cid, secret)), Some(rt)) = (self.cfg.google(), self.refresh_token.as_deref())
        else {
            return Err(NetErr::Status(401, String::new()));
        };
        match google::refresh(&self.agent, cid, secret, rt) {
            Ok(a) => {
                let t = a.token.clone();
                self.access = Some(a);
                Ok(t)
            }
            Err(RefreshErr::Revoked) => {
                log("google refresh token revoked or expired, reconnect needed");
                self.revoked = true;
                self.refresh_token = None;
                let _ = std::fs::remove_file(token_path());
                Err(NetErr::Status(401, String::new()))
            }
            Err(RefreshErr::BadClient) => {
                log("google rejected the client id or secret");
                self.bad_client = true;
                Err(NetErr::Status(401, String::new()))
            }
            Err(RefreshErr::Other(e)) => Err(e),
        }
    }

    fn gget(&mut self, url: &str, query: &[(&str, &str)]) -> Result<String, NetErr> {
        self.gsend("GET", url, query, None)
    }

    fn gsend(
        &mut self,
        method: &str,
        url: &str,
        query: &[(&str, &str)],
        body: Option<Body>,
    ) -> Result<String, NetErr> {
        let json = match &body {
            Some(Body::Json(v)) => Some(v.clone()),
            _ => None,
        };
        let empty = matches!(body, Some(Body::Empty));
        for attempt in 0..2 {
            let token = self.access_token()?;
            let mut req = self
                .agent
                .request(method, url)
                .set("Authorization", &format!("Bearer {token}"));
            for (k, v) in query {
                req = req.query(k, v);
            }
            let b = match (&json, empty) {
                (Some(v), _) => Some(Body::Json(v.clone())),
                (None, true) => Some(Body::Empty),
                _ => None,
            };
            match call(req, b) {
                Err(NetErr::Status(401, _)) if attempt == 0 && !self.revoked => self.access = None,
                r => return r,
            }
        }
        Err(NetErr::Status(401, String::new()))
    }

    fn refresh_calendar(&mut self) {
        let today = data::now().0;
        let range = (today.min(self.focus) - 1, today.max(self.focus) + 7);
        let t0 = Instant::now();
        match self.fetch_calendar(range) {
            Ok(events) => {
                log(&format!(
                    "calendar: {} events for {} days in {} ms",
                    events.len(),
                    range.1 - range.0 + 1,
                    t0.elapsed().as_millis()
                ));
                self.snap.events = events;
                self.snap.cal_range = Some(range);
            }
            Err(e) => log(&format!("calendar refresh failed, keeping last data: {e}")),
        }
    }

    fn fetch_calendar(&mut self, range: (i32, i32)) -> Result<Vec<data::LiveEvent>, NetErr> {
        let mut cals = Vec::new();
        let mut page: Option<String> = None;
        for _ in 0..10 {
            let mut q = vec![("maxResults", "250")];
            if let Some(p) = &page {
                q.push(("pageToken", p));
            }
            let text = self.gget(&google::calendar_list_url(), &q)?;
            let (mut c, next) = google::parse_calendar_list(&text)?;
            if page.is_none() {
                self.snap.calendars.clear();
            }
            self.snap.calendars.extend(c.iter().map(|c| CalInfo {
                id: c.id.clone(),
                name: c.name.clone(),
                color: c.color,
                writable: c.writable,
                primary: c.primary,
            }));
            cals.append(&mut c);
            page = next;
            if page.is_none() {
                break;
            }
        }
        let time_min = local_midnight_utc(range.0);
        let time_max = local_midnight_utc(range.1 + 1);
        let email = self.snap.email.clone();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for cal in &cals {
            let mut page: Option<String> = None;
            for _ in 0..10 {
                let mut q = vec![
                    ("timeMin", time_min.as_str()),
                    ("timeMax", time_max.as_str()),
                    ("singleEvents", "true"),
                    ("orderBy", "startTime"),
                    ("maxResults", "250"),
                ];
                if let Some(p) = &page {
                    q.push(("pageToken", p));
                }
                let text = self.gget(&google::events_url(&cal.id), &q)?;
                let ctx = google::Ctx {
                    cal: &cal.id,
                    cal_color: cal.color,
                    range,
                    email: &email,
                    to_local: &utc_to_local,
                };
                page = google::parse_events(&text, &ctx, &mut seen, &mut out)?;
                if page.is_none() {
                    break;
                }
            }
        }
        Ok(out)
    }

    fn refresh_mail(&mut self) {
        if self.snap.email.is_empty() {
            match self
                .gget(&google::profile_url(), &[])
                .and_then(|t| google::parse_profile(&t))
            {
                Ok(e) => self.snap.email = e,
                Err(e) => log(&format!("gmail profile: {e}")),
            }
        }
        let t0 = Instant::now();
        match self.fetch_mail() {
            Ok(mails) => {
                log(&format!(
                    "gmail: {} messages in {} ms",
                    mails.len(),
                    t0.elapsed().as_millis()
                ));
                let n = self.snap.dismissed.len();
                self.snap
                    .dismissed
                    .retain(|id| !mails.iter().any(|m| &m.id == id));
                if self.snap.dismissed.len() != n {
                    log("gmail: dropped stale local archive marks");
                }
                self.snap.mails = mails;
                self.snap.mails_loaded = true;
                self.snap.mail_note = None;
            }
            Err(e @ NetErr::Status(403, _)) => {
                log(&format!("gmail access denied: {e}"));
                self.snap.mail_note = Some(NOTE_GMAIL_DENIED.into());
            }
            Err(e) => log(&format!("gmail refresh failed, keeping last data: {e}")),
        }
    }

    fn fetch_mail(&mut self) -> Result<Vec<data::LiveMail>, NetErr> {
        let text = self.gget(
            &google::messages_url(),
            &[("q", google::MAIL_QUERY), ("maxResults", MAIL_COUNT)],
        )?;
        let email = self.snap.email.clone();
        let mut out = Vec::new();
        for m in google::parse_message_list(&text)? {
            let text = self.gget(
                &google::message_url(&m.id),
                &[
                    ("format", "metadata"),
                    ("metadataHeaders", "From"),
                    ("metadataHeaders", "Subject"),
                ],
            )?;
            out.push(google::parse_message(&text, &email)?);
        }
        Ok(out)
    }

    fn trim_dismissed(&mut self) {
        let n = self.snap.dismissed.len();
        if n > MAX_DISMISSED {
            self.snap.dismissed.drain(..n - MAX_DISMISSED);
        }
    }

    fn archive_mail(&mut self, id: String) {
        if !self.google_ready() {
            log("gmail archive skipped: google not connected");
            self.reply(Reply::ArchiveFailed {
                id,
                err: WriteErr::Reconnect,
            });
            return;
        }
        let t0 = Instant::now();
        match self.archive_request(&id) {
            Ok(()) => {
                log(&format!(
                    "gmail archive ok: message {id} in {} ms",
                    t0.elapsed().as_millis()
                ));
                self.snap.mails.retain(|m| m.id != id);
                self.snap.dismissed.retain(|d| d != &id);
                self.trim_dismissed();
                self.save_cache();
                self.publish();
                self.reply(Reply::Archived { id });
            }
            Err(e) => {
                log_net_failed("gmail archive", &id, &e);
                self.reply(Reply::ArchiveFailed {
                    id,
                    err: self.classify(&e),
                });
            }
        }
    }

    fn archive_request(&mut self, id: &str) -> Result<(), NetErr> {
        for attempt in 0..2 {
            let token = self.access_token()?;
            match google::archive_message(&self.agent, &token, id) {
                Err(NetErr::Status(401, _)) if attempt == 0 && !self.revoked => self.access = None,
                r => return r,
            }
        }
        Err(NetErr::Status(401, String::new()))
    }

    fn open_mail(&mut self, id: String) {
        if !self.google_ready() {
            self.reply(Reply::MailFailed {
                id,
                err: WriteErr::Reconnect,
            });
            return;
        }
        if self.snap.email.is_empty() {
            if let Ok(e) = self
                .gget(&google::profile_url(), &[])
                .and_then(|t| google::parse_profile(&t))
            {
                self.snap.email = e;
            }
        }
        let detail = self
            .gget(&google::message_url(&id), &[("format", "full")])
            .and_then(|t| google::parse_detail(&t, &self.snap.email, &utc_to_local));
        match detail {
            Ok(detail) => {
                log(&format!(
                    "gmail message {id} opened: {} chars of body",
                    detail.body.chars().count()
                ));
                self.reply(Reply::Mail { id, detail });
            }
            Err(e) => {
                log_net_failed("gmail message open", &id, &e);
                self.reply(Reply::MailFailed {
                    id,
                    err: self.classify(&e),
                });
            }
        }
    }

    fn close_task(&mut self, id: String) {
        if let Some(t) = self.snap.tasks.iter_mut().find(|t| t.id == id) {
            t.done = true;
            t.day = data::now().0;
        }
        if id.starts_with("local-") || self.cfg.todoist().is_none() {
            return;
        }
        let token = self.cfg.todoist_token.clone();
        match todoist::close(&self.agent, &token, &id) {
            Ok(()) => log("todoist: task closed"),
            Err(e) => log(&format!("todoist close failed: {e}")),
        }
        self.save_cache();
    }

    fn add_task(&mut self, title: String, day: i32, priority: u8) {
        if self.cfg.todoist().is_none() {
            return;
        }
        self.local_id += 1;
        self.snap.tasks.push(LiveTask {
            id: format!("local-{}", self.local_id),
            title: title.clone(),
            priority,
            day,
            done: false,
        });
        let (y, m, d) = data::civil_from_days(day);
        let date = format!("{y:04}-{m:02}-{d:02}");
        let token = self.cfg.todoist_token.clone();
        match todoist::add(&self.agent, &token, &title, &date, priority) {
            Ok(()) => {
                log("todoist: task added");
                self.refresh_tasks();
                self.publish();
                self.save_cache();
            }
            Err(e) => log(&format!("todoist add failed: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(connected: bool, revoked: bool, bad_client: bool, todoist_rejected: bool) -> Flags {
        Flags {
            connected,
            revoked,
            bad_client,
            todoist_rejected,
        }
    }

    #[test]
    fn notes_for_config_states() {
        let ok = flags(false, false, false, false);
        let empty = Config::default();
        assert_eq!(
            notes(&empty, &ok),
            (Some(NOTE_GOOGLE_KEYS), Some(NOTE_TODOIST_MISSING))
        );

        let todoist_only = Config::parse("todoist_token = \"t\"").unwrap();
        assert_eq!(notes(&todoist_only, &ok), (Some(NOTE_GOOGLE_KEYS), None));
        assert_eq!(
            notes(&todoist_only, &flags(false, false, false, true)).1,
            Some(NOTE_TODOIST_REJECTED)
        );

        let google = Config::parse(
            "google_client_id = \"i\"
google_client_secret = \"s\"",
        )
        .unwrap();
        assert_eq!(notes(&google, &ok).0, Some(NOTE_GOOGLE_CONNECT));
        assert_eq!(notes(&google, &flags(true, false, false, false)).0, None);
        assert_eq!(
            notes(&google, &flags(false, true, false, false)).0,
            Some(NOTE_GOOGLE_EXPIRED)
        );
        assert_eq!(
            notes(&google, &flags(true, false, true, false)).0,
            Some(NOTE_GOOGLE_BAD_KEYS)
        );
    }
}
