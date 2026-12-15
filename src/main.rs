#![windows_subsystem = "windows"]

mod config;
mod data;
mod events;
mod form;
mod google;
mod icon;
mod layout;
mod mock;
mod net;
mod secure;
mod sync;
mod sys;
mod todoist;
mod ui;
mod week_actions;
mod week_drag;
mod week_live;

use std::cell::RefCell;

use windows::core::{w, PCSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U;
use windows::Win32::Graphics::Dwm::{
    DwmFlush, DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, EndPaint,
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ScreenToClient, SetWindowRgn, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, RGN_OR,
};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, SetProcessWorkingSetSize,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForSystem, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL, VK_DOWN, VK_ESCAPE,
    VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, Shell_NotifyIconGetRect, Shell_NotifyIconW, ABM_GETTASKBARPOS, APPBARDATA,
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION, NIN_SELECT,
    NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW,
    GetWindowRect, GetWindowThreadProcessId, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage,
    RegisterClassExW, RegisterWindowMessageW, SetCursor, SetForegroundWindow, SetTimer, SetWindowPos,
    ShowWindow, TrackPopupMenu, TranslateMessage, CS_DBLCLKS, HWND_TOPMOST, IDC_ARROW, IDC_SIZENS,
    IDC_SIZEALL, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SM_CXSMICON,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CHAR, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY,
    WM_DPICHANGED, WM_ENDSESSION, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NULL, WM_PAINT, WM_QUERYENDSESSION, WM_SETCURSOR, WM_TIMER,
    WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::data::{Mail, Task};
use crate::form::{Act, Form, Other, Status, FORM_W};
use crate::google::WriteErr;
use crate::sys::{log, qpc, qpc_ms};
use crate::ui::{rect, Gfx, Hit, Panel, Sel, ViewMode, HEAD_H};

const WM_TRAY: u32 = WM_APP + 1;
const WM_SHOW_PANEL: u32 = WM_APP + 3;
const NIN_KEYSELECT: u32 = NIN_SELECT + 1;
const WM_MOUSELEAVE: u32 = 0x02a3;
const TRAY_ID: u32 = 1;
const TIMER_FADE: usize = 1;
const TIMER_POLL: usize = 2;
const TIMER_HOVER: usize = 3;
const TIMER_LEAVE: usize = 4;
const TIMER_DRAG: usize = 5;
const HOVER_OPEN_MS: u32 = 400;
const HOVER_CLOSE_MS: u64 = 300;
const NIN_POPUPOPEN: u32 = NIN_SELECT + 6;
const NIN_POPUPCLOSE: u32 = NIN_SELECT + 7;
const TRAY_MOUSEMOVE: u32 = 0x0200;
const CMD_AUTOSTART: usize = 1;
const CMD_QUIT: usize = 2;
const CMD_GOOGLE: usize = 3;
const CMD_CONFIG: usize = 4;
const STARTUP_QUIET_MS: u64 = 1500;

struct FormWin {
    hwnd: HWND,
    gfx: Gfx,
    form: Option<Form>,
    src: Option<(i32, usize)>,
    pos: (i32, i32),
    size: (i32, i32),
    mouse: Option<(f32, f32)>,
    tracking: bool,
    seq: u64,
}

struct App {
    hwnd: HWND,
    fw: FormWin,
    gfx: Gfx,
    panel: Panel,
    visible: bool,
    pinned: bool,
    hover_pending: bool,
    hover_block: bool,
    outside_since: Option<u64>,
    hidden_at: u64,
    open_t0: Option<i64>,
    dpi: f32,
    place: Placement,
    origin: (i32, i32),
    size: (i32, i32),
    tracking: bool,
    surrogate: Option<u16>,
    pub mail_undo: Option<MailUndo>,
    mail_src: Option<layout::Rect>,
    draft: Option<Draft>,
    sync: sync::Handle,
    drag: week_drag::Drag,
    live_seen: events::EventStore,
    live_backed_up: bool,
    live_batch: u64,
    live_pending: Option<PendingLive>,
    started_at: u64,
    start_cursor: POINT,
    cursor_moved: bool,
}

/// A mail removed optimistically by the archive icon, kept so that a failed
/// Gmail call can put it back exactly where it was.
struct MailUndo {
    index: usize,
    mail: Mail,
    id: String,
}

struct PendingLive {
    batch: u64,
    label: String,
    before: events::EventStore,
    after: events::EventStore,
    meta: std::collections::HashMap<String, data::EventMeta>,
    ops: Vec<week_live::LiveOp>,
}

/// What an event form was holding when the panel hid without saving it.
/// Memory only: quitting the app or waiting past DRAFT_MS drops it.
struct Draft {
    form: Form,
    src: Option<(i32, usize)>,
    at: u64,
}

const DRAFT_MS: u64 = 15 * 60 * 1000;

fn draft_fresh(age_ms: u64) -> bool {
    age_ms < DRAFT_MS
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static TASKBAR_CREATED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f))
}

fn set_attr<T>(hwnd: HWND, attr: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE, v: T) {
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, attr, (&v as *const T).cast(), size_of::<T>() as u32);
    }
}

fn corner_radius(dpi: f32) -> i32 {
    (8.0 * dpi / 96.0).round() as i32
}

fn apply_region(hwnd: HWND, w: i32, h: i32, radius: i32, round_left: bool, round_right: bool) {
    if w <= 0 || h <= 0 {
        return;
    }
    unsafe {
        let full = CreateRoundRectRgn(0, 0, w, h, radius * 2, radius * 2);
        if full.is_invalid() {
            return;
        }
        if !round_left {
            let square = CreateRectRgn(0, 0, radius, h);
            if !square.is_invalid() {
                let _ = CombineRgn(Some(full), Some(full), Some(square), RGN_OR);
                let _ = DeleteObject(square.into());
            }
        }
        if !round_right {
            let square = CreateRectRgn(w - radius, 0, w, h);
            if !square.is_invalid() {
                let _ = CombineRgn(Some(full), Some(full), Some(square), RGN_OR);
                let _ = DeleteObject(square.into());
            }
        }
        SetWindowRgn(hwnd, Some(full), true);
    }
}

fn tray(hwnd: HWND, add: bool) {
    unsafe {
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ID,
            ..Default::default()
        };
        if !add {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            return;
        }
        let size = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem());
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = icon::tray_icon(size);
        let tip = if sys::dev() {
            std::env::var("GLANCE_TIP")
                .ok()
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "Glance dev".to_string())
        } else {
            "Glance".to_string()
        };
        for (d, s) in nid.szTip.iter_mut().zip(tip.encode_utf16()) {
            *d = s;
        }
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let ok = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
        let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(nid.hIcon);
        log(&format!(
            "tray icon added={ok} size={size} rect={:?}",
            icon_rect(hwnd).map(|r| (r.left, r.top, r.right, r.bottom))
        ));
    }
}

#[derive(Default)]
struct Placement {
    icon: layout::Rect,
    edge: layout::Edge,
    usable: layout::Rect,
    margin: i32,
}

impl Placement {
    fn pos(&self, size: (i32, i32), dpi: f32) -> (i32, i32) {
        let focus = (size.0 / 2, (HEAD_H / 2.0 * dpi / 96.0).round() as i32);
        layout::popup_near_icon(self.icon, self.edge, self.usable, size, focus, self.margin)
    }
}

fn layout_rect(r: RECT) -> layout::Rect {
    layout::Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn shell_taskbar() -> Option<layout::Taskbar> {
    let mut data = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    if unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut data) } == 0 {
        return None;
    }
    let rect = layout_rect(data.rc);
    (rect.width() > 0 && rect.height() > 0).then(|| layout::Taskbar {
        edge: layout::edge_from_abe(data.uEdge),
        rect,
    })
}

fn icon_rect(hwnd: HWND) -> Option<RECT> {
    let id = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: hwnd,
        uID: TRAY_ID,
        ..Default::default()
    };
    unsafe { Shell_NotifyIconGetRect(&id).ok() }
}

fn cursor_in(r: Option<RECT>) -> bool {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    r.is_some_and(|r| pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom)
}

fn apply_week_cursor(a: &App) {
    let id = if a.panel.mode != ViewMode::Week {
        IDC_ARROW
    } else {
        match a.panel.week_cursor {
            ui::week::Cursor::Move => IDC_SIZEALL,
            ui::week::Cursor::Resize => IDC_SIZENS,
            ui::week::Cursor::Arrow => IDC_ARROW,
        }
    };
    unsafe {
        let _ = SetCursor(Some(LoadCursorW(None, id).unwrap_or_default()));
    }
}

fn window_rect(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r).ok().map(|_| r) }
}

fn key_down(vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

fn trim_memory() {
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// What the event form does when a click lands on the main panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Away {
    /// No form was open; the click proceeds with nothing to close.
    None,
    /// Close the open form, then reopen it for the clicked row (event or Add event).
    Reopen,
    /// Close the open form; the click is not a form opener.
    Close,
}

fn form_away(open: bool, hit: Option<Hit>) -> Away {
    if !open {
        return Away::None;
    }
    match hit {
        Some(Hit::Event(_)) | Some(Hit::AddEvent) => Away::Reopen,
        _ => Away::Close,
    }
}

fn clock() -> (i32, u32) {
    mock::clock().unwrap_or_else(data::now)
}

impl App {
    fn live_label(&self) -> String {
        let status = self.panel.week_ui.status.as_deref().unwrap_or("");
        if status.starts_with("Moved") {
            "move".into()
        } else if status.starts_with("Resized") {
            "resize".into()
        } else if status == "Duplicated" {
            "duplicate".into()
        } else if status == "Deleted" {
            "delete".into()
        } else if status == "Saved" {
            "edit".into()
        } else if status == "Created" {
            "create".into()
        } else {
            "undo".into()
        }
    }

    fn ensure_live_backup(&mut self) -> Result<(), String> {
        if self.live_backed_up {
            return Ok(());
        }
        let snap = self
            .panel
            .store
            .snapshot()
            .cloned()
            .ok_or_else(|| "no live snapshot".to_string())?;
        let root = week_live::backup_root();
        let week_start = week_live::visible_week_start(&self.panel);
        let path = week_live::save_backup(&snap, week_start, &root)?;
        log(&format!("backup saved: {}", path.display()));
        self.live_backed_up = true;
        Ok(())
    }

    fn dispatch_live(&mut self) {
        if self.panel.mock || !self.panel.store.is_live() || self.panel.live_busy {
            return;
        }
        if self.panel.events.all() == self.live_seen.all() {
            return;
        }
        let before = self.live_seen.clone();
        let after = self.panel.events.clone();
        if let Err(e) = self.ensure_live_backup() {
            log(&format!("backup failed, write cancelled: {e}"));
            self.panel.events = before.clone();
            self.live_seen = before;
            self.panel.week_ui.undo = None;
            self.panel.week_ui.undo_rect = None;
            self.panel.week_ui.status = Some("Not saved: backup failed".into());
            return;
        }
        let label = self.live_label();
        let calendars = self.panel.store.calendars();
        let ops = week_live::plan(&before, &after, &self.panel.live_meta, &calendars);
        if ops.is_empty() {
            self.live_seen = after;
            return;
        }
        self.live_batch += 1;
        let batch = self.live_batch;
        log(&format!(
            "week live write: {label} batch={batch} ops={}",
            ops.len()
        ));
        self.panel.live_busy = true;
        self.live_seen = after.clone();
        self.live_pending = Some(PendingLive {
            batch,
            label,
            before,
            after,
            meta: self.panel.live_meta.clone(),
            ops: ops.clone(),
        });
        self.sync.send(sync::Cmd::Live { batch, ops });
    }

    fn week_live_reply(
        &mut self,
        batch: u64,
        result: Result<Vec<week_live::Created>, WriteErr>,
    ) {
        let Some(p) = self.live_pending.take() else {
            return;
        };
        if p.batch != batch {
            self.live_pending = Some(p);
            return;
        }
        self.panel.live_busy = false;
        let root = week_live::backup_root();
        match result {
            Ok(created) => {
                log(&format!(
                    "week live write ok: {} batch={batch} ops={}",
                    p.label,
                    p.ops.len()
                ));
                if let Err(e) = week_live::append_log(
                    &root,
                    &week_live::LogRecord {
                        label: &p.label,
                        ops: &p.ops,
                        before: &p.before,
                        after: &p.after,
                        meta: &p.meta,
                        result: "ok",
                        error: None,
                    },
                ) {
                    log(&format!("write-log append failed: {e}"));
                }
                for c in created {
                    if let Some(tag) = c.tag {
                        if self.panel.week_ui.sel.as_deref() == Some(tag.as_str()) {
                            self.panel.week_ui.sel = Some(c.id.clone());
                        }
                    }
                }
                self.update();
            }
            Err(err) => {
                log(&format!(
                    "week live write failed: {} batch={batch}: {err:?}",
                    p.label
                ));
                let err_text = format!("{err:?}");
                if let Err(e) = week_live::append_log(
                    &root,
                    &week_live::LogRecord {
                        label: &p.label,
                        ops: &p.ops,
                        before: &p.before,
                        after: &p.after,
                        meta: &p.meta,
                        result: "error",
                        error: Some(&err_text),
                    },
                ) {
                    log(&format!("write-log append failed: {e}"));
                }
                self.panel.events = p.before.clone();
                self.live_seen = p.before;
                self.panel.week_ui.undo = None;
                self.panel.week_ui.undo_rect = None;
                self.panel.week_ui.status = Some(week_live::error_line(err).into());
                self.update();
            }
        }
    }

    fn update(&mut self) {
        self.dispatch_live();
        self.panel.build(&self.gfx);
        let s = self.dpi / 96.0;
        let w = (self.panel.width() * s).ceil() as i32;
        let h = (self.panel.height * s).ceil() as i32;
        if self.visible && (w != self.size.0 || h != self.size.1) {
            let width_changed = w != self.size.0;
            self.size = (w, h);
            if width_changed {
                self.origin = self.place.pos(self.size, self.dpi);
            }
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    self.origin.0,
                    self.origin.1,
                    self.size.0,
                    self.size.1,
                    SWP_NOACTIVATE,
                );
            }
            self.shape_panel();
            if self.fw.form.is_some() {
                self.form_place();
            }
        }
        if self.visible && self.panel.mail_view.is_some() {
            let (x, y) = self.mail_position(self.mail_src);
            self.move_panel(x, y);
        }
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
        if self.fw.form.is_some() {
            self.form_update();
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

    fn open_new_event(&mut self) {
        let p = &self.panel;
        let others = self.others(p.day);
        self.fw.seq += 1;
        let f = Form::new_event(
            p.day,
            p.today,
            p.now,
            &others,
            p.calendars(),
            self.fw.seq,
        );
        self.panel.sel = Some(Sel::Add);
        self.fw.src = None;
        log("event form opened: new");
        self.open_form(f);
    }

    fn open_edit_event(&mut self, i: usize) {
        let day = self.panel.day;
        let cals = self.panel.calendars();
        self.fw.seq += 1;
        let seq = self.fw.seq;
        let (f, id, rule) = if self.panel.mock {
            let Some(c) = self.panel.events.on(day).into_iter().nth(i).cloned() else {
                return;
            };
            let ev = c.to_data();
            let f = Form::edit(&ev, day, i, cals, seq);
            (f, Some(c.id.clone()), None)
        } else {
            let Some(e) = self.panel.store.days.get(&day).and_then(|d| d.events.get(i)) else {
                return;
            };
            let f = Form::edit(e, day, i, cals, seq);
            let id = e.meta.as_ref().map(|m| m.id.clone());
            let rule = e.meta.as_ref().and_then(|m| {
                m.recurring
                    .as_ref()
                    .map(|master| (m.cal.clone(), master.clone()))
            });
            (f, id, rule)
        };
        if let (Some((cal, master)), true) = (rule, self.panel.store.is_live()) {
            self.sync.send(sync::Cmd::Rule {
                seq,
                cal,
                id: master,
            });
        }
        self.panel.sel = Some(Sel::Event(day, i, id));
        self.fw.src = Some((day, i));
        log("event form opened: edit");
        self.open_form(f);
    }

    fn open_week_event(&mut self, id: &str, day: i32) {
        let cals = self.panel.calendars();
        self.fw.seq += 1;
        let seq = self.fw.seq;
        let Some(c) = self.panel.events.get(id).cloned() else {
            return;
        };
        let meta = self.panel.live_meta.get(id).cloned();
        let check_day = if self.panel.mock { c.day } else { day };
        let ev = if self.panel.mock {
            c.to_data()
        } else {
            week_live::event_for_form(&c, meta.as_ref())
        };
        let rule = meta.as_ref().and_then(|m| {
            m.recurring
                .as_ref()
                .map(|master| (m.cal.clone(), master.clone()))
        });
        let f = Form::edit(&ev, check_day, 0, cals, seq);
        if let (Some((cal, master)), true) = (rule, self.panel.store.is_live()) {
            self.sync.send(sync::Cmd::Rule {
                seq,
                cal,
                id: master,
            });
        }
        self.fw.src = None;
        log("event form opened: edit");
        self.open_form(f);
    }

    fn open_week_new(&mut self, day: i32, start: u32) {
        let p = &self.panel;
        let others = self.others(day);
        self.fw.seq += 1;
        let (start, end) = week_actions::new_event_range(start);
        let mut f = Form::new_event(day, p.today, p.now, &others, p.calendars(), self.fw.seq);
        f.start = start;
        f.end = end;
        self.fw.src = None;
        log("event form opened: new");
        self.open_form(f);
    }

    fn after_week_actions(&mut self) {
        if let Some(req) = week_actions::take_open(&mut self.panel) {
            match req {
                week_actions::Open::Edit { id, day } => self.open_week_event(&id, day),
                week_actions::Open::New { day, start } => self.open_week_new(day, start),
            }
        }
        self.update();
    }

    fn open_form(&mut self, f: Form) {
        self.fw.form = Some(f);
        self.fw.mouse = None;
        self.form_place();
        unsafe {
            let _ = SetForegroundWindow(self.fw.hwnd);
        }
    }

    fn close_form(&mut self, focus_main: bool) {
        if self.fw.form.is_none() {
            self.draft = None;
            return;
        }
        self.draft = None;
        self.drop_form();
        if focus_main && self.visible {
            unsafe {
                let _ = SetForegroundWindow(self.hwnd);
            }
        }
        if self.visible {
            self.panel.build(&self.gfx);
            self.shape_panel();
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    fn drop_form(&mut self) {
        self.fw.form = None;
        self.fw.src = None;
        self.fw.mouse = None;
        self.panel.sel = None;
        unsafe {
            let _ = ShowWindow(self.fw.hwnd, SW_HIDE);
        }
        log("event form closed");
    }

    fn stash_form(&mut self) {
        let Some(form) = self.fw.form.take() else {
            self.draft = None;
            return;
        };
        if !form.dirty {
            self.draft = None;
            return;
        }
        self.draft = Some(Draft {
            src: self.fw.src,
            form,
            at: unsafe { GetTickCount64() },
        });
        log("event form draft kept");
    }

    fn restore_draft(&mut self) {
        let Some(draft) = self.draft.take() else {
            return;
        };
        let age = unsafe { GetTickCount64() }.saturating_sub(draft.at);
        if !draft_fresh(age) {
            log("event form draft expired");
            return;
        }
        if self.fw.form.is_some() {
            return;
        }
        self.fw.src = draft.src;
        let day = draft.form.day;
        let chars = draft.form.title.chars().count();
        log(&format!(
            "event form draft restored: day={day} title_chars={chars} age={age} ms"
        ));
        self.open_form(draft.form);
    }

    fn form_size(&mut self) -> Option<(i32, i32)> {
        let others = self.fw.form.as_ref().map(|f| self.others(f.day));
        let f = self.fw.form.as_mut()?;
        let s = self.dpi / 96.0;
        f.build(&self.fw.gfx, self.fw.mouse, &others.unwrap_or_default());
        let usable = self.place.usable;
        let max_h = usable.height() - 2 * self.place.margin;
        Some((
            (FORM_W * s).ceil() as i32,
            ((f.height * s).ceil() as i32).min(max_h.max(1)),
        ))
    }

    fn form_position(&self, size: (i32, i32)) -> (i32, i32) {
        let s = self.dpi / 96.0;
        let margin = (8.0 * s).round() as i32;
        let usable = self.place.usable;
        let panel = layout::Rect {
            left: self.origin.0,
            top: self.origin.1,
            right: self.origin.0 + self.size.0,
            bottom: self.origin.1 + self.size.1,
        };
        let x = layout::left_of_panel(panel, usable, size.0);
        let row = match self.fw.src {
            Some((d, i)) if d == self.panel.day => self.panel.event_rows.get(i).copied(),
            _ => self.panel.add_row,
        };
        let y = match row {
            Some(row) => {
                let source = layout::Rect {
                    left: self.origin.0 + (row.left * s).round() as i32,
                    top: self.origin.1 + (row.top * s).round() as i32,
                    right: self.origin.0 + (row.right * s).round() as i32,
                    bottom: self.origin.1 + (row.bottom * s).round() as i32,
                };
                layout::centred_on_row(source, usable, size.1, margin)
            }
            None => layout::centred_on_row(panel, usable, size.1, margin),
        };
        (x, y)
    }

    fn mail_row_rect(&self, i: usize) -> Option<layout::Rect> {
        let s = self.dpi / 96.0;
        let row = self.panel.mail_rows.get(i)?;
        Some(layout::Rect {
            left: self.origin.0 + (row.left * s).round() as i32,
            top: self.origin.1 + (row.top * s).round() as i32,
            right: self.origin.0 + (row.right * s).round() as i32,
            bottom: self.origin.1 + (row.bottom * s).round() as i32,
        })
    }

    fn mail_position(&self, src: Option<layout::Rect>) -> (i32, i32) {
        let s = self.dpi / 96.0;
        let margin = (8.0 * s).round() as i32;
        let panel = layout::Rect {
            left: self.origin.0,
            top: self.origin.1,
            right: self.origin.0 + self.size.0,
            bottom: self.origin.1 + self.size.1,
        };
        let source = src.unwrap_or(panel);
        let y = layout::centred_on_row(source, self.place.usable, self.size.1, margin);
        (self.origin.0, y)
    }

    fn move_panel(&mut self, x: i32, y: i32) {
        if (x, y) == self.origin {
            return;
        }
        self.origin = (x, y);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                self.size.0,
                self.size.1,
                SWP_NOACTIVATE,
            );
        }
        log(&format!("panel moved to ({x},{y})"));
    }

    fn form_place(&mut self) {
        let Some(size) = self.form_size() else {
            return;
        };
        let pos = self.form_position(size);
        let fw = &mut self.fw;
        fw.pos = pos;
        fw.size = size;
        unsafe {
            let _ = SetWindowPos(
                fw.hwnd,
                Some(HWND_TOPMOST),
                pos.0,
                pos.1,
                size.0,
                size.1,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        self.shape_form();
        self.shape_panel();
        self.form_paint();
    }

    fn form_update(&mut self) {
        let Some(size) = self.form_size() else {
            return;
        };
        let fw = &mut self.fw;
        let moved = size != fw.size;
        fw.size = size;
        let hwnd = fw.hwnd;
        let pos = fw.pos;
        let visible =
            unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd).as_bool() };
        if moved || !visible {
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    pos.0,
                    pos.1,
                    size.0,
                    size.1,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            self.shape_form();
        }
        self.form_paint();
    }

    fn form_paint(&mut self) {
        let fw = &mut self.fw;
        let Some(f) = fw.form.as_ref() else {
            return;
        };
        let size = D2D_SIZE_U {
            width: fw.size.0 as u32,
            height: fw.size.1 as u32,
        };
        let clip = rect(0.0, 0.0, FORM_W, 10000.0);
        if let Err(e) = fw.gfx.draw(fw.hwnd, &f.prims, clip, size, self.dpi) {
            log(&format!("form draw failed: {e}"));
        }
    }

    fn shape_panel(&self) {
        let radius = corner_radius(self.dpi);
        let round_left = self.fw.form.is_none();
        apply_region(
            self.hwnd,
            self.size.0,
            self.size.1,
            radius,
            round_left,
            true,
        );
    }

    fn shape_form(&self) {
        let radius = corner_radius(self.dpi);
        apply_region(
            self.fw.hwnd,
            self.fw.size.0,
            self.fw.size.1,
            radius,
            true,
            false,
        );
    }

    fn form_act(&mut self, act: Act) {
        match act {
            Act::None => return,
            Act::Redraw => {}
            Act::Close => {
                self.close_form(true);
                return;
            }
            Act::Open(link) => sys::open_url(&link),
            Act::Save => self.save_form(),
            Act::Delete => self.delete_form(),
        }
        if self.fw.form.is_some() {
            self.form_update();
        }
    }

    fn save_form(&mut self) {
        let live_week =
            !self.panel.mock && self.panel.store.is_live() && self.panel.mode == ViewMode::Week;
        if self.panel.mock || live_week {
            let Some(f) = self.fw.form.as_ref() else {
                return;
            };
            let day = f.day;
            let title = f.title.trim().to_string();
            let start = if f.all_day { 0 } else { f.start };
            let end = if f.all_day { 1440 } else { f.end.min(1440) };
            let week = self.panel.mode == ViewMode::Week;
            let place = f.place.clone();
            let tz = f.tz.clone();
            let recurring = f.recurring.clone();
            let cal = f.cal.clone();
            let notes = f.notes.clone();
            let all_day = f.all_day;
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
                let _ = self.panel.events.update_event(&id, patch, events::Scope::This);
                if live_week {
                    if let Some(m) = self.panel.live_meta.get_mut(&id) {
                        m.cal = cal;
                        m.location = place;
                        m.tz = tz;
                        m.recurring = recurring;
                        m.notes = notes;
                        m.from = (f.day, start);
                        m.to = (f.day, end % 1440);
                    }
                }
                Some(id)
            } else {
                let id = self.panel.events.create(events::NewEvent {
                    title,
                    day: f.day,
                    start,
                    end,
                    all_day: f.all_day,
                    color: f.color,
                    calendar: f.cal.clone(),
                    notes: f.notes.clone(),
                });
                if live_week {
                    self.panel.live_meta.insert(
                        id.clone(),
                        data::EventMeta {
                            id: id.clone(),
                            cal,
                            recurring,
                            organizer: None,
                            guests: 0,
                            location: place,
                            notes,
                            tz,
                            from: (f.day, start),
                            to: (f.day + if all_day { 1 } else { 0 }, if all_day { 0 } else { end % 1440 }),
                        },
                    );
                }
                Some(id)
            };
            if self.panel.mock {
                log("mock event saved locally");
            } else {
                log("live event saved locally");
            }
            if week {
                let text = if created { "Created" } else { "Saved" };
                week_actions::form_after(&mut self.panel, text, new_id.as_deref());
            }
            self.close_form(true);
            self.set_day(day);
            self.update();
            return;
        }
        let live = self.panel.store.is_live();
        let Some(f) = self.fw.form.as_mut() else {
            return;
        };
        if live {
            f.status = Status::Saving;
            log("event save sent");
            self.sync
                .send(sync::Cmd::Save(f.write(&data::local_offset)));
            return;
        }
        let ev = f.as_event();
        let day = f.day;
        if let Some((d, i)) = self.fw.src {
            if let Some(list) = self.panel.store.days.get_mut(&d) {
                if i < list.events.len() {
                    list.events.remove(i);
                }
            }
        }
        let list = &mut self.panel.store.days.entry(day).or_default().events;
        list.push(ev);
        list.sort_by_key(|e| (!e.all_day, e.start, e.end));
        log("sample event saved locally");
        self.close_form(true);
        self.set_day(day);
        self.update();
    }

    fn delete_form(&mut self) {
        let live_week =
            !self.panel.mock && self.panel.store.is_live() && self.panel.mode == ViewMode::Week;
        if self.panel.mock || live_week {
            let Some(f) = self.fw.form.as_ref() else {
                return;
            };
            let id = f.id.clone();
            let day = f.day;
            let week = self.panel.mode == ViewMode::Week;
            if week {
                week_actions::form_before(&mut self.panel);
            }
            if let Some(id) = id {
                let _ = self.panel.events.delete_event(&id, events::Scope::This);
            }
            if self.panel.mock {
                log("mock event deleted locally");
            } else {
                log("live event deleted locally");
            }
            if week {
                week_actions::form_after(&mut self.panel, "Deleted", None);
            }
            self.close_form(true);
            if self.panel.mode == ViewMode::Day {
                self.set_day(day);
            }
            self.update();
            return;
        }
        let live = self.panel.store.is_live();
        let Some(f) = self.fw.form.as_mut() else {
            return;
        };
        if live {
            if let (Some(cal), Some(id)) = (f.orig_cal.clone(), f.id.clone()) {
                f.status = Status::Deleting;
                log("event delete sent");
                self.sync.send(sync::Cmd::Delete {
                    seq: f.seq,
                    cal,
                    id,
                });
            }
            return;
        }
        if let Some((d, i)) = self.fw.src {
            if let Some(list) = self.panel.store.days.get_mut(&d) {
                if i < list.events.len() {
                    list.events.remove(i);
                }
            }
        }
        log("sample event deleted locally");
        self.close_form(true);
        self.update();
    }

    fn replies(&mut self) {
        for r in self.sync.replies() {
            if self.mail_reply(&r) {
                continue;
            }
            let r = match r {
                sync::Reply::Week { batch, result } => {
                    self.week_live_reply(batch, result);
                    continue;
                }
                other => other,
            };
            let Some(f) = self.fw.form.as_mut() else {
                continue;
            };
            match r {
                sync::Reply::Saved { seq, day } if seq == f.seq => {
                    log("event saved");
                    self.close_form(true);
                    self.set_day(day);
                    self.update();
                }
                sync::Reply::Deleted { seq } if seq == f.seq => {
                    log("event deleted");
                    self.close_form(true);
                    self.update();
                }
                sync::Reply::Failed { seq, err } if seq == f.seq => {
                    let deleting = f.status == Status::Deleting;
                    f.status = Status::Failed(err, deleting);
                    self.form_update();
                }
                sync::Reply::Rule { seq, text } if seq == f.seq => {
                    f.rule = Some(text);
                    self.form_update();
                }
                _ => {}
            }
        }
    }

    fn mail_reply(&mut self, r: &sync::Reply) -> bool {
        match r {
            sync::Reply::Archived { id } => {
                self.mail_undo = None;
                self.panel.mail_error = None;
                log(&format!("mail archived in Gmail: {id}"));
                self.update();
                true
            }
            sync::Reply::ArchiveFailed { id, err } => {
                log(&format!("mail archive failed: {err:?}"));
                if !self.mail_undo.as_ref().is_some_and(|u| u.id == *id) {
                    return true;
                }
                let Some(u) = self.mail_undo.take() else {
                    return true;
                };
                let at = u.index.min(self.panel.store.mails.len());
                self.panel.store.mails.insert(at, u.mail);
                self.panel.mail_error = Some(archive_err(*err).to_string());
                self.update();
                true
            }
            sync::Reply::Mail { id, detail } => {
                if let Some(v) = self.panel.mail_view.as_mut().filter(|v| v.id == *id) {
                    v.from = detail.from.clone();
                    v.subject = detail.subject.clone();
                    v.date = detail.date.clone();
                    v.body = detail.body.clone();
                    v.link = detail.link.clone();
                    v.loading = false;
                    v.error = None;
                    log(&format!(
                        "mail shown in the panel: {} chars",
                        detail.body.chars().count()
                    ));
                    self.update();
                }
                true
            }
            sync::Reply::MailFailed { id, err } => {
                log(&format!("mail open failed: {err:?}"));
                if let Some(v) = self.panel.mail_view.as_mut().filter(|v| v.id == *id) {
                    v.loading = false;
                    v.error = Some(mail_err(*err).to_string());
                    self.update();
                }
                true
            }
            _ => false,
        }
    }

    fn form_key(&mut self, vk: u16) {
        let Some(f) = self.fw.form.as_mut() else {
            return;
        };
        let act = match vk {
            v if v == VK_ESCAPE.0 => f.escape(),
            v if v == VK_TAB.0 => {
                f.tab(key_down(VK_SHIFT));
                Act::Redraw
            }
            v if v == VK_RETURN.0 => f.enter(key_down(VK_CONTROL)),
            v if v == VK_UP.0 => f.arrow(1, true),
            v if v == VK_DOWN.0 => f.arrow(-1, true),
            v if v == VK_LEFT.0 => f.arrow(-1, false),
            v if v == VK_RIGHT.0 => f.arrow(1, false),
            _ => Act::None,
        };
        self.form_act(act);
    }

    fn form_char(&mut self, c: u16) {
        let Some(f) = self.fw.form.as_mut() else {
            return;
        };
        let act = match c {
            0x08 => f.backspace(false),
            0x7f => f.backspace(true),
            0x16 => f.type_text(&clipboard_text()),
            0x20 => f.space(),
            0xd800..=0xdbff => {
                self.surrogate = Some(c);
                Act::None
            }
            c if c > 0x20 => {
                let units: Vec<u16> = self.surrogate.take().into_iter().chain([c]).collect();
                f.type_text(&String::from_utf16_lossy(&units))
            }
            _ => Act::None,
        };
        self.form_act(act);
    }

    fn form_mouse(&self, lp: LPARAM) -> (f32, f32) {
        let s = self.dpi / 96.0;
        let x = (lp.0 & 0xffff) as i16 as f32 / s;
        let y = ((lp.0 >> 16) & 0xffff) as i16 as f32 / s;
        (x, y)
    }

    fn show(&mut self, t0: i64, pinned: bool) {
        self.pinned = pinned;
        self.outside_since = None;
        let (today, now) = clock();
        let p = &mut self.panel;
        p.store.refresh(today);
        (p.today, p.now, p.day) = (today, now, today);
        p.scroll = 0.0;
        p.focus = false;
        p.mouse = None;
        p.fading.clear();
        p.mail_view = None;
        p.mail_sel = None;
        p.mail_error = None;
        self.mail_undo = None;
        self.mail_src = None;
        self.sync.send(sync::Cmd::Opened);
        unsafe {
            let icon = match icon_rect(self.hwnd) {
                Some(r) => layout_rect(r),
                None => {
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    layout::Rect {
                        left: pt.x,
                        top: pt.y,
                        right: pt.x + 1,
                        bottom: pt.y + 1,
                    }
                }
            };
            let pt = POINT {
                x: (icon.left + icon.right) / 2,
                y: (icon.top + icon.bottom) / 2,
            };
            let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(mon, &mut mi);
            let (mut dx, mut dy) = (96, 96);
            let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            self.dpi = dx as f32;
            let s = self.dpi / 96.0;
            let taskbar = shell_taskbar();
            let usable =
                layout::usable_area(layout_rect(mi.rcMonitor), layout_rect(mi.rcWork), taskbar);
            let fallback = taskbar.map_or(layout::Edge::Bottom, |t| t.edge);
            self.place = Placement {
                icon,
                edge: layout::icon_edge(icon, usable, fallback),
                usable,
                margin: (12.0 * s).round() as i32,
            };
            let room = usable.height() - 2 * self.place.margin;
            self.panel.limit = Some(room as f32 / s);
            self.panel.build(&self.gfx);
            self.size = (
                (self.panel.width() * s).ceil() as i32,
                (self.panel.height * s).ceil() as i32,
            );
            self.open_t0 = Some(t0);
            self.visible = true;
            let (x, y) = self.place.pos(self.size, self.dpi);
            self.origin = (x, y);
            let below = usable.bottom - self.place.margin - y;
            self.panel.limit = Some(below as f32 / s);
            log(&format!(
                "panel at ({x},{y}) {}x{} edge={:?} icon={:?}",
                self.size.0, self.size.1, self.place.edge, self.place.icon
            ));
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                self.size.0,
                self.size.1,
                SWP_SHOWWINDOW,
            );
            self.shape_panel();
            self.paint();
            let _ = SetForegroundWindow(self.hwnd);
            SetTimer(Some(self.hwnd), TIMER_POLL, 1000, None);
            if !pinned {
                SetTimer(Some(self.hwnd), TIMER_LEAVE, 100, None);
            }
        }
        self.restore_draft();
    }

    fn pin(&mut self) {
        if self.visible && !self.pinned {
            self.pinned = true;
            log("panel pinned");
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_LEAVE);
                let _ = SetForegroundWindow(self.hwnd);
            }
        }
    }

    fn over_icon(&self) -> bool {
        cursor_in(icon_rect(self.hwnd))
    }

    fn over_panel(&self) -> bool {
        self.visible
            && (cursor_in(window_rect(self.hwnd))
                || (self.fw.form.is_some() && cursor_in(window_rect(self.fw.hwnd))))
    }

    fn hover_tick(&mut self) {
        if !self.visible {
            if !self.over_icon() {
                self.hover_block = false;
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_LEAVE);
                }
            }
            return;
        }
        if self.pinned || self.over_icon() || self.over_panel() {
            self.outside_since = None;
            return;
        }
        let now = unsafe { GetTickCount64() };
        let since = *self.outside_since.get_or_insert(now);
        if now - since >= HOVER_CLOSE_MS {
            log("hover panel closed after leave");
            self.hide();
        }
    }

    fn hide(&mut self) {
        if !self.visible {
            return;
        }
        if self.fw.form.is_some() {
            self.stash_form();
            self.drop_form();
        }
        self.visible = false;
        self.pinned = false;
        self.hidden_at = unsafe { GetTickCount64() };
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_POLL);
            let _ = KillTimer(Some(self.hwnd), TIMER_LEAVE);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            if self.over_icon() {
                self.hover_block = true;
                SetTimer(Some(self.hwnd), TIMER_LEAVE, 100, None);
            }
        }
        trim_memory();
    }

    fn paint(&mut self) {
        let size = D2D_SIZE_U {
            width: self.size.0 as u32,
            height: self.size.1 as u32,
        };
        let (prims, clip) = self.panel.scene();
        if let Err(e) = self.gfx.draw(self.hwnd, prims, clip, size, self.dpi) {
            log(&format!("draw failed: {e}"));
        }
        if let Some(t0) = self.open_t0.take() {
            let drawn = qpc_ms(t0);
            unsafe {
                let _ = DwmFlush();
            }
            log(&format!(
                "open: drawn {drawn:.1} ms, composed {:.1} ms after click",
                qpc_ms(t0)
            ));
        }
    }

    fn mouse(&mut self, lp: LPARAM) -> (f32, f32) {
        let s = self.dpi / 96.0;
        let x = (lp.0 & 0xffff) as i16 as f32 / s;
        let y = ((lp.0 >> 16) & 0xffff) as i16 as f32 / s;
        (x, y)
    }

    fn data_arrived(&mut self) {
        let Some(snap) = self.sync.take() else {
            return;
        };
        let p = &mut self.panel;
        p.store.set_live(snap);
        let (today, now) = clock();
        let refreshed = p.store.refresh(today);
        if !p.mock && p.store.is_live() {
            week_live::sync_panel(p);
            self.live_seen = p.events.clone();
        }
        if refreshed && self.visible {
            if p.today != today {
                (p.today, p.day) = (today, today);
            }
            p.now = now;
            p.fading.clear();
            self.update();
        }
    }

    fn just_started(&self) -> bool {
        unsafe { GetTickCount64() }.saturating_sub(self.started_at) < STARTUP_QUIET_MS
    }

    fn cursor_moved_since_start(&mut self) -> bool {
        if self.cursor_moved {
            return true;
        }
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        self.cursor_moved = pt.x != self.start_cursor.x || pt.y != self.start_cursor.y;
        if !self.cursor_moved {
            log("tray hover ignored: cursor has not moved since startup");
        }
        self.cursor_moved
    }

    fn set_day(&mut self, day: i32) {
        if !self.panel.store.covers(day) {
            self.sync.send(sync::Cmd::Focus(day));
        }
        if self.panel.day != day {
            self.panel.day = day;
            self.panel.scroll = 0.0;
            self.panel.fading.clear();
        }
    }

    fn refit_limit(&mut self) {
        let s = self.dpi / 96.0;
        self.panel.limit = None;
        self.panel.build(&self.gfx);
        let size = (
            (self.panel.width() * s).ceil() as i32,
            (self.panel.height * s).ceil() as i32,
        );
        let (_, y) = self.place.pos(size, self.dpi);
        let below = self.place.usable.bottom - self.place.margin - y;
        self.panel.limit = Some(below as f32 / s);
    }

    fn click(&mut self, pos: (f32, f32)) {
        let hit = self.panel.hits_at(Some(pos)).last().copied();
        let mode = self.panel.mode;
        if self.panel.week_ui.prompt.is_some() {
            if let Some(Hit::WeekPrompt(i)) = hit {
                week_actions::resolve_prompt(&mut self.panel, i);
                self.update();
            }
            return;
        }
        if form_away(self.fw.form.is_some(), hit) != Away::None {
            self.close_form(false);
        }
        self.panel.focus = hit == Some(Hit::Add);
        if mode == ViewMode::Week && week_actions::click(&mut self.panel, pos) {
            self.after_week_actions();
            return;
        }
        let p = &mut self.panel;
        match hit {
            Some(Hit::Prev) => {
                let step = if self.panel.mode == ViewMode::Week { 7 } else { 1 };
                self.set_day(self.panel.day - step);
            }
            Some(Hit::Next) => {
                let step = if self.panel.mode == ViewMode::Week { 7 } else { 1 };
                self.set_day(self.panel.day + step);
            }
            Some(Hit::Today) => self.set_day(self.panel.today),
            Some(Hit::ModeDay) => {
                self.panel.mode = ViewMode::Day;
                self.refit_limit();
            }
            Some(Hit::ModeWeek) => {
                self.panel.mode = ViewMode::Week;
                self.panel.mail_view = None;
                self.panel.mail_sel = None;
                self.mail_src = None;
                self.refit_limit();
            }
            Some(Hit::WeekDay(day)) => {
                self.panel.mode = ViewMode::Day;
                self.set_day(day);
                self.refit_limit();
            }
            Some(Hit::Check(i)) => {
                let day = p.day;
                if let Some(t) = p.store.days.get_mut(&day).and_then(|d| d.tasks.get_mut(i)) {
                    if !t.done {
                        t.done = true;
                        log("task completed");
                        if let Some(id) = t.id.clone() {
                            p.store.complete(&id);
                            self.sync.send(sync::Cmd::Close(id));
                        }
                        if day == p.today {
                            p.fading.push((day, i));
                            unsafe {
                                SetTimer(Some(self.hwnd), TIMER_FADE, 650, None);
                            }
                        }
                    }
                }
            }
            Some(Hit::Archive(i)) => {
                if i < p.store.mails.len() {
                    let m = p.store.mails.remove(i);
                    p.mail_sel = None;
                    p.mail_error = None;
                    log("mail archive requested");
                    match m.id.clone().filter(|_| p.store.is_live()) {
                        Some(id) => {
                            self.mail_undo = Some(MailUndo {
                                index: i,
                                mail: m,
                                id: id.clone(),
                            });
                            self.sync.send(sync::Cmd::Archive(id));
                        }
                        None => log("mail hidden from the panel (sample data)"),
                    }
                }
            }
            Some(Hit::Mail(i)) => {
                p.mail_sel = Some(i);
                log("mail row selected");
            }
            Some(Hit::MailBack) => self.close_mail_view(),
            Some(Hit::MailGmail) => match p.mail_view.as_ref().map(|v| v.link.clone()) {
                Some(link) if !link.is_empty() => sys::open_url(&link),
                _ => log("mail has no link (sample data)"),
            },
            Some(Hit::MailLink(k)) => {
                let link = p
                    .mail_view
                    .as_ref()
                    .map(|v| ui::urls_in(&v.body))
                    .and_then(|links| links.get(k).cloned());
                match link {
                    Some(link) => sys::open_url(&link),
                    None => log("mail link vanished"),
                }
            }
            Some(Hit::Reply(i) | Hit::Open(i)) => {
                match p.store.mails.get(i).and_then(|m| m.link.clone()) {
                    Some(link) => sys::open_url(&link),
                    None => log("mail has no link (sample data)"),
                }
            }
            Some(Hit::Join(i)) => {
                let day = p.day;
                match p
                    .store
                    .days
                    .get(&day)
                    .and_then(|d| d.events.get(i))
                    .and_then(|e| e.meet.clone())
                {
                    Some(link) if p.store.is_live() => sys::open_url(&link),
                    _ => log("join: no live meeting link (sample data)"),
                }
            }
            Some(Hit::Event(i)) => self.open_edit_event(i),
            Some(Hit::AddEvent) => self.open_new_event(),
            Some(Hit::Task(i)) => {
                let day = p.day;
                if let Some(id) = p
                    .store
                    .days
                    .get(&day)
                    .and_then(|d| d.tasks.get(i))
                    .and_then(|t| t.id.clone())
                    .filter(|id| !id.starts_with("local-"))
                {
                    sys::open_url(&todoist::task_link(&id));
                }
            }
            _ => {}
        }
        self.update();
    }

    fn add_task(&mut self) {
        let text = self.panel.input.trim().to_string();
        self.panel.input.clear();
        let Some((title, priority)) = todoist::parse_new_task(&text) else {
            return;
        };
        let mut chars = title.chars();
        let Some(first) = chars.next() else {
            return;
        };
        let title: String = first.to_uppercase().chain(chars).collect();
        log("task added");
        let day = self.panel.day;
        if self.panel.store.is_live() {
            self.sync.send(sync::Cmd::Add {
                title: title.clone(),
                day,
                priority,
            });
        }
        self.panel
            .store
            .days
            .entry(day)
            .or_default()
            .tasks
            .push(Task {
                title,
                priority,
                done: false,
                late: None,
                id: None,
            });
    }

    fn double_click(&mut self, pos: (f32, f32)) {
        let hit = self.panel.hits_at(Some(pos)).last().copied();
        log(&format!("double click on {hit:?}"));
        if self.panel.mode == ViewMode::Week && week_actions::double_click(&mut self.panel, pos) {
            self.after_week_actions();
            return;
        }
        if let Some(Hit::Mail(i)) = hit {
            self.open_mail(i);
        }
    }

    fn open_mail(&mut self, i: usize) {
        let Some(m) = self.panel.store.mails.get(i).cloned() else {
            return;
        };
        let live = self.panel.store.is_live();
        self.mail_src = self.mail_row_rect(i);
        let id = m.id.clone().filter(|_| live).unwrap_or_default();
        self.panel.mail_sel = Some(i);
        self.panel.mail_error = None;
        self.panel.scroll = 0.0;
        self.panel.mail_view = Some(ui::MailOpen {
            id: id.clone(),
            from: m.from.clone(),
            subject: m.subject.clone(),
            date: String::new(),
            body: if live {
                String::new()
            } else {
                "Sample data: connect Google to read the real message.".to_string()
            },
            link: m.link.clone().unwrap_or_default(),
            loading: !id.is_empty(),
            error: None,
        });
        log("mail opened in the panel");
        if !id.is_empty() {
            self.sync.send(sync::Cmd::OpenMail(id));
        }
        self.update();
    }

    fn close_mail_view(&mut self) {
        if self.panel.mail_view.take().is_some() {
            self.panel.scroll = 0.0;
            self.mail_src = None;
            log("mail view closed");
            self.update();
            let (x, y) = self.place.pos(self.size, self.dpi);
            self.move_panel(x, y);
        }
    }

    fn char(&mut self, c: u16) {
        if !self.panel.focus {
            return;
        }
        match c {
            0x08 => {
                self.panel.input.pop();
            }
            0x0d => self.add_task(),
            0x16 => self.panel.input.push_str(&clipboard_text()),
            0xd800..=0xdbff => self.surrogate = Some(c),
            c if c >= 0x20 => {
                let units: Vec<u16> = self.surrogate.take().into_iter().chain([c]).collect();
                self.panel.input.push_str(&String::from_utf16_lossy(&units));
            }
            _ => return,
        }
        self.update();
    }

    fn key(&mut self, vk: u16) {
        if vk == VK_ESCAPE.0 && self.drag.cancel(&mut self.panel) {
            let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_DRAG) };
            self.update();
            return;
        }
        if self.panel.mode == ViewMode::Week && week_actions::key(&mut self.panel, vk) {
            self.after_week_actions();
            return;
        }
        if vk == VK_ESCAPE.0 {
            if self.fw.form.is_some() {
                self.close_form(false);
            } else if self.panel.mail_view.is_some() {
                self.close_mail_view();
            } else {
                self.hide();
            }
            return;
        }
        if self.panel.focus {
            return;
        }
        if self.panel.mail_view.is_some() {
            match vk {
                v if v == VK_DOWN.0 => self.panel.scroll += 48.0,
                v if v == VK_UP.0 => self.panel.scroll -= 48.0,
                v if v == VK_RETURN.0 => return,
                _ => return,
            }
            self.panel.scroll = self.panel.scroll.clamp(0.0, self.panel.max_scroll());
            self.update();
            return;
        }
        if vk == VK_RETURN.0 {
            if let Some(i) = self.panel.mail_sel {
                self.open_mail(i);
            }
            return;
        }
        let step = if self.panel.mode == ViewMode::Week { 7 } else { 1 };
        let p = &self.panel;
        match vk {
            v if v == VK_LEFT.0 => self.set_day(p.day - step),
            v if v == VK_RIGHT.0 => self.set_day(p.day + step),
            v if v == b'T' as u16 => self.set_day(p.today),
            _ => return,
        }
        self.update();
    }
}

fn archive_err(e: WriteErr) -> &'static str {
    match e {
        WriteErr::Offline => "Not archived: no connection. Mail kept.",
        WriteErr::Scope => "Not archived: reconnect Google to allow Gmail changes.",
        WriteErr::Reconnect => "Not archived: Google sign-in expired. Reconnect Google.",
        WriteErr::Api => "Not archived: Gmail refused the request. Mail kept.",
    }
}

fn mail_err(e: WriteErr) -> &'static str {
    match e {
        WriteErr::Offline => "No connection. Try again.",
        WriteErr::Scope => "Reconnect Google to read the message.",
        WriteErr::Reconnect => "Google sign-in expired. Reconnect Google.",
        WriteErr::Api => "Gmail could not load this message.",
    }
}

fn clipboard_text() -> String {
    unsafe {
        if OpenClipboard(None).is_err() {
            return String::new();
        }
        let mut out = String::new();
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT.0 as u32) {
            let hg = windows::Win32::Foundation::HGLOBAL(h.0);
            let p = GlobalLock(hg) as *const u16;
            if !p.is_null() {
                let len = (0..).take_while(|&i| *p.add(i) != 0).count();
                out = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
                let _ = GlobalUnlock(hg);
            }
        }
        let _ = CloseClipboard();
        out.lines().next().unwrap_or("").to_string()
    }
}

fn context_pos(hwnd: HWND, lp: LPARAM, dpi: f32) -> Option<(f32, f32)> {
    let sx = (lp.0 & 0xffff) as u16 as i16 as i32;
    let sy = ((lp.0 >> 16) & 0xffff) as u16 as i16 as i32;
    if sx == -1 && sy == -1 {
        return None;
    }
    let mut pt = POINT { x: sx, y: sy };
    unsafe {
        let _ = ScreenToClient(hwnd, &mut pt);
    }
    let s = dpi / 96.0;
    Some((pt.x as f32 / s, pt.y as f32 / s))
}

fn context_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let connected = with_app(|a| a.panel.store.google_connected()).unwrap_or(false);
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_GOOGLE,
            if connected {
                w!("Reconnect Google")
            } else {
                w!("Connect Google")
            },
        );
        let _ = AppendMenuW(menu, MF_STRING, CMD_CONFIG, w!("Open config file"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let on = sys::autostart_enabled();
        if !sys::dev() {
            let _ = AppendMenuW(
                menu,
                MF_STRING | if on { MF_CHECKED } else { MF_UNCHECKED },
                CMD_AUTOSTART,
                w!("Start at login"),
            );
        }
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, w!("Quit"));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        log(&format!("menu closed, autostart={on} cmd={}", cmd.0));
        match cmd.0 as usize {
            CMD_AUTOSTART => sys::set_autostart(!on),
            CMD_QUIT => quit(hwnd),
            CMD_GOOGLE => {
                if config::load().google().is_some() {
                    with_app(|a| a.sync.send(sync::Cmd::Connect));
                } else {
                    log("connect google: keys missing, opening config.toml");
                    sys::open_in_notepad(&config::ensure());
                }
            }
            CMD_CONFIG => sys::open_in_notepad(&config::ensure()),
            _ => {}
        }
    }
}

fn quit(hwnd: HWND) {
    log("quit");
    tray(hwnd, false);
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let handled = |r: Option<()>| -> Option<LRESULT> { r.map(|_| LRESULT(0)) };
    let result: Option<LRESULT> = match msg {
        WM_SHOW_PANEL => handled(with_app(|a| {
            if a.visible {
                a.pin();
            } else {
                log("panel opened by a second launch");
                a.show(qpc(), true);
            }
        })),
        WM_TRAY => match (lp.0 & 0xffff) as u32 {
            ev @ (NIN_SELECT | NIN_KEYSELECT) => {
                let t0 = qpc();
                handled(with_app(|a| {
                    a.hover_pending = false;
                    let _ = KillTimer(Some(hwnd), TIMER_HOVER);
                    if a.visible && !a.pinned {
                        a.pin();
                    } else if a.visible {
                        a.hide();
                    } else if a.just_started() {
                        log(&format!("tray select event {ev:#x} ignored during startup"));
                    } else if GetTickCount64().saturating_sub(a.hidden_at) > 400 {
                        log(&format!("tray select event {ev:#x}"));
                        a.show(t0, true);
                    }
                }))
            }
            TRAY_MOUSEMOVE => handled(with_app(|a| {
                if !a.visible
                    && !a.hover_pending
                    && !a.hover_block
                    && !a.just_started()
                    && a.cursor_moved_since_start()
                {
                    a.hover_pending = true;
                    SetTimer(Some(hwnd), TIMER_HOVER, HOVER_OPEN_MS, None);
                }
            })),
            NIN_POPUPOPEN => {
                log("tray popup open");
                Some(LRESULT(0))
            }
            NIN_POPUPCLOSE => handled(with_app(|a| {
                log("tray popup close");
                if a.hover_pending && !a.over_icon() {
                    a.hover_pending = false;
                    let _ = KillTimer(Some(hwnd), TIMER_HOVER);
                }
            })),
            WM_CONTEXTMENU => {
                with_app(|a| a.hide());
                context_menu(hwnd);
                Some(LRESULT(0))
            }
            _ => Some(LRESULT(0)),
        },
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            with_app(|a| {
                if a.visible {
                    a.paint();
                }
            });
            let _ = EndPaint(hwnd, &ps);
            Some(LRESULT(0))
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xffff) as u32 == WA_INACTIVE {
                with_app(|a| {
                    if lp.0 != 0 && lp.0 == a.fw.hwnd.0 as isize {
                        return;
                    }
                    if a.pinned || !(a.over_icon() || a.over_panel()) {
                        a.hide();
                    }
                });
            }
            None
        }
        WM_MOUSEMOVE => handled(with_app(|a| {
            let pos = a.mouse(lp);
            if a.drag.active() {
                a.panel.mouse = Some(pos);
                if a.drag.pointer_move(&mut a.panel, pos) {
                    a.update();
                }
                apply_week_cursor(a);
                return;
            }
            if !a.tracking {
                a.tracking = true;
                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                });
            }
            let before = a.panel.hits_at(a.panel.mouse);
            let hover_before = a.panel.mouse;
            a.panel.mouse = Some(pos);
            if a.panel.hits_at(Some(pos)) != before || a.panel.mouse != hover_before {
                a.update();
            }
            apply_week_cursor(a);
        })),
        WM_MOUSELEAVE => handled(with_app(|a| {
            a.tracking = false;
            a.panel.mouse = None;
            a.update();
            apply_week_cursor(a);
        })),
        WM_LBUTTONDOWN => handled(with_app(|a| {
            let pos = a.mouse(lp);
            if a.panel.mode == ViewMode::Week {
                a.pin();
                if a.drag.pointer_down(&a.panel, pos) {
                    unsafe {
                        let _ = SetTimer(Some(hwnd), TIMER_DRAG, 16, None);
                    }
                    return;
                }
            }
            a.pin();
            a.click(pos);
        })),
        WM_LBUTTONUP => handled(with_app(|a| {
            if a.drag.active() {
                let pos = a.mouse(lp);
                a.panel.mouse = Some(pos);
                let changed = a.drag.pointer_up(&mut a.panel, pos);
                let _ = unsafe { KillTimer(Some(hwnd), TIMER_DRAG) };
                if !a.tracking {
                    a.tracking = true;
                    let _ = unsafe {
                        TrackMouseEvent(&mut TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        })
                    };
                }
                if changed {
                    a.update();
                }
                apply_week_cursor(a);
            }
        })),
        WM_LBUTTONDBLCLK => handled(with_app(|a| {
            let pos = a.mouse(lp);
            a.pin();
            a.double_click(pos);
        })),
        WM_MOUSEWHEEL => handled(with_app(|a| {
            let delta = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
            if a.panel.mode == ViewMode::Week {
                week_actions::dismiss(&mut a.panel);
                a.panel.scroll_week(-delta * 48.0);
            } else {
                let max = a.panel.max_scroll();
                a.panel.scroll = (a.panel.scroll - delta * 48.0).clamp(0.0, max);
            }
            a.update();
        })),
        WM_KEYDOWN => handled(with_app(|a| a.key(wp.0 as u16))),
        WM_CONTEXTMENU => {
            let ours = with_app(|a| {
                if !a.visible || a.panel.mode != ViewMode::Week {
                    return false;
                }
                if a.drag.active() {
                    return true;
                }
                if a.panel.week_ui.prompt.is_some() {
                    week_actions::cancel_prompt(&mut a.panel);
                    a.update();
                    return true;
                }
                if a.panel.week_ui.menu.is_some() {
                    week_actions::dismiss(&mut a.panel);
                    a.update();
                    return true;
                }
                let pos = context_pos(hwnd, lp, a.dpi);
                if week_actions::context_menu(&mut a.panel, pos) {
                    a.pin();
                    a.after_week_actions();
                    return true;
                }
                false
            })
            .unwrap_or(false);
            if ours {
                Some(LRESULT(0))
            } else {
                with_app(|a| a.hide());
                context_menu(hwnd);
                Some(LRESULT(0))
            }
        }
        WM_CHAR => handled(with_app(|a| a.char(wp.0 as u16))),
        WM_TIMER => handled(with_app(|a| match wp.0 {
            TIMER_FADE => {
                let _ = KillTimer(Some(hwnd), TIMER_FADE);
                a.panel.fading.clear();
                a.update();
            }
            TIMER_HOVER => {
                let _ = KillTimer(Some(hwnd), TIMER_HOVER);
                a.hover_pending = false;
                if !a.visible && !a.hover_block && a.over_icon() {
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    log(&format!("tray hover open, cursor ({},{})", pt.x, pt.y));
                    a.show(qpc(), false);
                }
            }
            TIMER_LEAVE => a.hover_tick(),
            TIMER_DRAG => {
                if a.drag.tick(&mut a.panel) {
                    a.update();
                }
            }
            TIMER_POLL if a.panel.store.refresh(a.panel.today) => {
                a.panel.fading.clear();
                a.update();
            }
            _ => {}
        })),
        sync::WM_DATA => handled(with_app(|a| a.data_arrived())),
        sync::WM_REPLY => handled(with_app(|a| a.replies())),
        WM_SETCURSOR if (lp.0 & 0xffff) as u32 == 1 => {
            with_app(|a| apply_week_cursor(a));
            Some(LRESULT(1))
        }
        WM_DPICHANGED => Some(LRESULT(0)),
        WM_QUERYENDSESSION => {
            log("query end session");
            Some(LRESULT(1))
        }
        WM_ENDSESSION => {
            log(&format!("end session ending={}", wp.0 != 0));
            if wp.0 != 0 {
                tray(hwnd, false);
            }
            Some(LRESULT(0))
        }
        WM_CLOSE => {
            quit(hwnd);
            Some(LRESULT(0))
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            Some(LRESULT(0))
        }
        m if m != 0 && m == TASKBAR_CREATED.with(|c| c.get()) => {
            log("taskbar created, re-adding tray icon");
            tray(hwnd, true);
            Some(LRESULT(0))
        }
        _ => None,
    };
    result.unwrap_or_else(|| DefWindowProcW(hwnd, msg, wp, lp))
}

fn main_class() -> windows::core::PCWSTR {
    if sys::dev() {
        w!("GlanceDevWnd")
    } else {
        w!("GlanceWnd")
    }
}

unsafe fn flyout_frame(hwnd: HWND) {
    set_attr(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, 1i32);
    set_attr(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND);
    set_attr(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, 1i32);
}

unsafe extern "system" fn form_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let handled = |r: Option<()>| -> Option<LRESULT> { r.map(|_| LRESULT(0)) };
    let result: Option<LRESULT> = match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            with_app(|a| a.form_paint());
            let _ = EndPaint(hwnd, &ps);
            Some(LRESULT(0))
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xffff) as u32 == WA_INACTIVE {
                with_app(|a| {
                    if a.fw.form.is_none() || (lp.0 != 0 && lp.0 == a.hwnd.0 as isize) {
                        return;
                    }
                    log("event form lost focus to another window");
                    a.hide();
                });
            }
            None
        }
        WM_MOUSEMOVE => handled(with_app(|a| {
            let pos = a.form_mouse(lp);
            if !a.fw.tracking {
                a.fw.tracking = true;
                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                });
            }
            let before =
                a.fw.form
                    .as_ref()
                    .and_then(|f| a.fw.mouse.and_then(|m| f.hit_at(m)));
            a.fw.mouse = Some(pos);
            let after = a.fw.form.as_ref().and_then(|f| f.hit_at(pos));
            if before != after {
                a.form_update();
            }
        })),
        WM_MOUSELEAVE => handled(with_app(|a| {
            a.fw.tracking = false;
            a.fw.mouse = None;
            a.form_update();
        })),
        WM_LBUTTONDOWN => handled(with_app(|a| {
            let pos = a.form_mouse(lp);
            a.fw.mouse = Some(pos);
            if let Some(act) = a.fw.form.as_mut().map(|f| f.click(pos)) {
                a.form_act(act);
            }
        })),
        WM_LBUTTONDBLCLK => handled(with_app(|a| {
            let pos = a.form_mouse(lp);
            a.fw.mouse = Some(pos);
            if let Some(act) = a.fw.form.as_mut().map(|f| f.click(pos)) {
                a.form_act(act);
            }
        })),
        WM_MOUSEWHEEL => handled(with_app(|a| {
            let delta = ((wp.0 >> 16) & 0xffff) as i16;
            let s = a.dpi / 96.0;
            let x = ((lp.0 & 0xffff) as i16 as i32 - a.fw.pos.0) as f32 / s;
            let y = (((lp.0 >> 16) & 0xffff) as i16 as i32 - a.fw.pos.1) as f32 / s;
            let dir = if delta > 0 { 1 } else { -1 };
            if let Some(act) = a.fw.form.as_mut().map(|f| f.wheel((x, y), dir)) {
                a.form_act(act);
            }
        })),
        WM_KEYDOWN => handled(with_app(|a| a.form_key(wp.0 as u16))),
        WM_CHAR => handled(with_app(|a| a.form_char(wp.0 as u16))),
        _ => None,
    };
    result.unwrap_or_else(|| DefWindowProcW(hwnd, msg, wp, lp))
}

unsafe fn dark_menus() {
    type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
    type FlushMenuThemes = unsafe extern "system" fn();
    if let Ok(ux) = LoadLibraryW(w!("uxtheme.dll")) {
        if let Some(f) = GetProcAddress(ux, PCSTR(135 as *const u8)) {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, SetPreferredAppMode>(f)(2);
        }
        if let Some(f) = GetProcAddress(ux, PCSTR(136 as *const u8)) {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, FlushMenuThemes>(f)();
        }
    }
}

unsafe fn show_running_instance() {
    let Ok(hwnd) = FindWindowW(main_class(), None) else {
        return;
    };
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid != 0 {
        let _ = AllowSetForegroundWindow(pid);
    }
    let _ = PostMessageW(Some(hwnd), WM_SHOW_PANEL, WPARAM(0), LPARAM(0));
}

fn main() {
    let t0 = qpc();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _mutex = CreateMutexW(
            None,
            false,
            if sys::dev() {
                w!("Local\\GlanceDev.SingleInstance")
            } else {
                w!("Local\\Glance.SingleInstance")
            },
        );
        if GetLastError() == ERROR_ALREADY_EXISTS {
            log("another instance is running, asking it to open the panel");
            show_running_instance();
            return;
        }
        sys::init_autostart();
        sys::com_init();
        config::ensure();
        dark_menus();
        TASKBAR_CREATED.with(|c| c.set(RegisterWindowMessageW(w!("TaskbarCreated"))));

        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: main_class(),
            ..Default::default()
        };
        RegisterClassExW(&class);
        RegisterClassExW(&WNDCLASSEXW {
            lpfnWndProc: Some(form_proc),
            lpszClassName: w!("GlanceFormWnd"),
            ..class
        });
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            main_class(),
            w!("Glance"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(hinst.into()),
            None,
        ) else {
            log("window creation failed");
            return;
        };
        flyout_frame(hwnd);
        let Ok(fhwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            w!("GlanceFormWnd"),
            w!("Glance event"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            Some(hwnd),
            None,
            Some(hinst.into()),
            None,
        ) else {
            log("form window creation failed");
            return;
        };
        flyout_frame(fhwnd);

        let gfx = match Gfx::new() {
            Ok(g) => g,
            Err(e) => {
                log(&format!("graphics init failed: {e}"));
                return;
            }
        };
        let mut fgfx = match Gfx::new() {
            Ok(g) => g,
            Err(e) => {
                log(&format!("graphics init failed: {e}"));
                return;
            }
        };
        fgfx.tint = [53.0 / 255.0, 53.0 / 255.0, 53.0 / 255.0, 1.0];
        let mut panel = Panel::default();
        panel.week_scroll = ui::week::DEFAULT_SCROLL;
        if mock::enabled() {
            panel.mock = true;
            panel.events = mock::store();
            log("mock mode: GLANCE_MOCK active");
        }
        let sync = if panel.mock {
            sync::Handle::mock()
        } else {
            sync::start(hwnd)
        };
        let mut app = App {
            hwnd,
            fw: FormWin {
                hwnd: fhwnd,
                gfx: fgfx,
                form: None,
                src: None,
                pos: (0, 0),
                size: (0, 0),
                mouse: None,
                tracking: false,
                seq: 0,
            },
            gfx,
            panel,
            visible: false,
            pinned: false,
            hover_pending: false,
            hover_block: false,
            outside_since: None,
            hidden_at: 0,
            open_t0: None,
            dpi: 96.0,
            place: Placement::default(),
            origin: (0, 0),
            size: (360, (HEAD_H as i32) * 4),
            tracking: false,
            surrogate: None,
            mail_undo: None,
            mail_src: None,
            draft: None,
            sync,
            drag: week_drag::Drag::default(),
            live_seen: events::EventStore::default(),
            live_backed_up: false,
            live_batch: 0,
            live_pending: None,
            started_at: GetTickCount64(),
            start_cursor: {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                pt
            },
            cursor_moved: false,
        };
        let (today, now) = clock();
        app.panel.store.refresh(today);
        app.panel.today = today;
        app.panel.now = now;
        app.panel.day = today;
        app.panel.build(&app.gfx);
        app.paint();
        APP.with(|a| *a.borrow_mut() = Some(app));
        tray(hwnd, true);
        log(&format!("started in {:.1} ms", qpc_ms(t0)));
        trim_memory();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_away_closes_the_form_but_not_the_click() {
        // With a form open, every panel click closes it; event and Add-event clicks
        // also reopen it in the right mode (not swallowed), other clicks only close.
        assert_eq!(form_away(true, Some(Hit::Event(2))), Away::Reopen);
        assert_eq!(form_away(true, Some(Hit::AddEvent)), Away::Reopen);
        assert_eq!(form_away(true, Some(Hit::Task(0))), Away::Close);
        assert_eq!(form_away(true, Some(Hit::Prev)), Away::Close);
        assert_eq!(form_away(true, None), Away::Close);
        assert_eq!(form_away(false, Some(Hit::Event(2))), Away::None);
        assert_eq!(form_away(false, Some(Hit::AddEvent)), Away::None);
    }
}

#[cfg(test)]
mod draft_tests {
    use super::*;

    #[test]
    fn draft_expires_after_fifteen_minutes() {
        assert!(draft_fresh(0));
        assert!(draft_fresh(DRAFT_MS - 1));
        assert!(!draft_fresh(DRAFT_MS));
        assert!(!draft_fresh(DRAFT_MS * 3));
    }
}
