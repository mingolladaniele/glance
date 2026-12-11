#![windows_subsystem = "windows"]

mod config;
mod data;
mod google;
mod icon;
mod layout;
mod net;
mod secure;
mod sync;
mod sys;
mod todoist;
mod ui;

use std::cell::RefCell;

use windows::core::{w, PCSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U;
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmFlush, DwmSetWindowAttribute, DWMSBT_TRANSIENTWINDOW,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, SetProcessWorkingSetSize,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForSystem, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_LEFT, VK_RIGHT,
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
    RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow, SetTimer, SetWindowPos,
    ShowWindow, TrackPopupMenu, TranslateMessage, HWND_TOPMOST, IDC_ARROW, MF_CHECKED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SM_CXSMICON, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SW_HIDE, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WA_INACTIVE, WM_ACTIVATE, WM_APP,
    WM_CHAR, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_DPICHANGED, WM_ENDSESSION, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NULL, WM_PAINT, WM_QUERYENDSESSION, WM_TIMER,
    WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::data::Task;
use crate::sys::{log, qpc, qpc_ms};
use crate::ui::{Gfx, Hit, Panel, HEAD_H, WIDTH};

const WM_TRAY: u32 = WM_APP + 1;
const WM_SHOW_PANEL: u32 = WM_APP + 3;
const NIN_KEYSELECT: u32 = NIN_SELECT + 1;
const WM_MOUSELEAVE: u32 = 0x02a3;
const TRAY_ID: u32 = 1;
const TIMER_FADE: usize = 1;
const TIMER_POLL: usize = 2;
const TIMER_HOVER: usize = 3;
const TIMER_LEAVE: usize = 4;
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

struct App {
    hwnd: HWND,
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
    sync: sync::Handle,
    started_at: u64,
    start_cursor: POINT,
    cursor_moved: bool,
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
        for (d, s) in nid.szTip.iter_mut().zip("Glance".encode_utf16()) {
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

fn window_rect(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r).ok().map(|_| r) }
}

fn trim_memory() {
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

impl App {
    fn update(&mut self) {
        self.panel.build(&self.gfx);
        let h = (self.panel.height * self.dpi / 96.0).ceil() as i32;
        if self.visible && h != self.size.1 {
            self.size.1 = h;
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    self.origin.0,
                    self.origin.1,
                    self.size.0,
                    h,
                    SWP_NOACTIVATE,
                );
            }
        }
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn show(&mut self, t0: i64, pinned: bool) {
        self.pinned = pinned;
        self.outside_since = None;
        let (today, now) = data::now();
        let p = &mut self.panel;
        p.store.refresh(today);
        (p.today, p.now, p.day) = (today, now, today);
        p.scroll = 0.0;
        p.focus = false;
        p.mouse = None;
        p.fading.clear();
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
                (WIDTH * s).ceil() as i32,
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
            self.paint();
            let _ = SetForegroundWindow(self.hwnd);
            SetTimer(Some(self.hwnd), TIMER_POLL, 1000, None);
            if !pinned {
                SetTimer(Some(self.hwnd), TIMER_LEAVE, 100, None);
            }
        }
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
        self.visible && cursor_in(window_rect(self.hwnd))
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
        if let Err(e) = self.gfx.draw(self.hwnd, &self.panel, size, self.dpi) {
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
        let (today, now) = data::now();
        if p.store.refresh(today) && self.visible {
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

    fn click(&mut self, pos: (f32, f32)) {
        let hit = self.panel.hits_at(Some(pos)).last().copied();
        self.panel.focus = hit == Some(Hit::Add);
        let p = &mut self.panel;
        match hit {
            Some(Hit::Prev) => self.set_day(self.panel.day - 1),
            Some(Hit::Next) => self.set_day(self.panel.day + 1),
            Some(Hit::Today) => self.set_day(self.panel.today),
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
                    log("mail hidden from the panel");
                    if let Some(id) = m.id {
                        p.store.dismiss(&id);
                        self.sync.send(sync::Cmd::Dismiss(id));
                    }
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
            Some(Hit::Event(i)) => {
                let day = p.day;
                match p
                    .store
                    .days
                    .get(&day)
                    .and_then(|d| d.events.get(i))
                    .and_then(|e| e.link.clone())
                {
                    Some(link) => sys::open_url(&link),
                    None => log("event has no link (sample data)"),
                }
            }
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
        if vk == VK_ESCAPE.0 {
            self.hide();
            return;
        }
        if self.panel.focus {
            return;
        }
        let p = &self.panel;
        match vk {
            v if v == VK_LEFT.0 => self.set_day(p.day - 1),
            v if v == VK_RIGHT.0 => self.set_day(p.day + 1),
            v if v == b'T' as u16 => self.set_day(p.today),
            _ => return,
        }
        self.update();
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
        let _ = AppendMenuW(
            menu,
            MF_STRING | if on { MF_CHECKED } else { MF_UNCHECKED },
            CMD_AUTOSTART,
            w!("Start at login"),
        );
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
                    if a.pinned || !(a.over_icon() || a.over_panel()) {
                        a.hide();
                    }
                });
            }
            None
        }
        WM_MOUSEMOVE => handled(with_app(|a| {
            let pos = a.mouse(lp);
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
            a.panel.mouse = Some(pos);
            if a.panel.hits_at(Some(pos)) != before {
                a.update();
            }
        })),
        WM_MOUSELEAVE => handled(with_app(|a| {
            a.tracking = false;
            a.panel.mouse = None;
            a.update();
        })),
        WM_LBUTTONDOWN => handled(with_app(|a| {
            let pos = a.mouse(lp);
            a.pin();
            a.click(pos);
        })),
        WM_MOUSEWHEEL => handled(with_app(|a| {
            let delta = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
            let max = a.panel.max_scroll();
            a.panel.scroll = (a.panel.scroll - delta * 48.0).clamp(0.0, max);
            a.update();
        })),
        WM_KEYDOWN => handled(with_app(|a| a.key(wp.0 as u16))),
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
            TIMER_POLL if a.panel.store.refresh(a.panel.today) => {
                a.panel.fading.clear();
                a.update();
            }
            _ => {}
        })),
        sync::WM_DATA => handled(with_app(|a| a.data_arrived())),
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
    let Ok(hwnd) = FindWindowW(w!("GlanceWnd"), None) else {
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
        let _mutex = CreateMutexW(None, false, w!("Local\\Glance.SingleInstance"));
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
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: w!("GlanceWnd"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            w!("GlanceWnd"),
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
        set_attr(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, 1i32);
        set_attr(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
        set_attr(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW);
        set_attr(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, 1i32);
        let _ = DwmExtendFrameIntoClientArea(
            hwnd,
            &MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            },
        );

        let gfx = match Gfx::new() {
            Ok(g) => g,
            Err(e) => {
                log(&format!("graphics init failed: {e}"));
                return;
            }
        };
        let mut app = App {
            hwnd,
            gfx,
            panel: Panel::default(),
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
            sync: sync::start(hwnd),
            started_at: GetTickCount64(),
            start_cursor: {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                pt
            },
            cursor_moved: false,
        };
        let (today, _) = data::now();
        app.panel.store.refresh(today);
        app.panel.today = today;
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
