use std::io::Write;
use std::path::PathBuf;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
    RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
};

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const APPROVED_KEY: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const VALUE: PCWSTR = w!("Glance");

pub fn dev() -> bool {
    std::env::var_os("GLANCE_DIR").is_some_and(|d| !d.is_empty())
}

pub fn app_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("GLANCE_DIR").filter(|d| !d.is_empty()) {
        let dir = PathBuf::from(d);
        let _ = std::fs::create_dir_all(&dir);
        return dir;
    }
    let dir = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Glance");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn log(msg: &str) {
    let path = app_dir().join("glance.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = std::fs::remove_file(&path);
    }
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let line = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} {msg}
",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
        );
        let _ = f.write_all(line.as_bytes());
    }
}

pub fn qpc() -> i64 {
    let mut v = 0;
    unsafe {
        let _ = QueryPerformanceCounter(&mut v);
    }
    v
}

pub fn qpc_ms(since: i64) -> f64 {
    let mut f = 1;
    unsafe {
        let _ = QueryPerformanceFrequency(&mut f);
    }
    (qpc() - since) as f64 * 1000.0 / f as f64
}

fn run_value_exists() -> bool {
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        ) == ERROR_SUCCESS
    }
}

fn approved_by_windows() -> bool {
    let mut data = [0u8; 12];
    let mut size = data.len() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            APPROVED_KEY,
            VALUE,
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    r != ERROR_SUCCESS || size == 0 || data[0] & 1 == 0
}

pub fn autostart_enabled() -> bool {
    run_value_exists() && approved_by_windows()
}

pub fn set_autostart(on: bool) {
    unsafe {
        if on {
            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            let cmd = HSTRING::from(format!("\"{}\"", exe.display()));
            let bytes = (cmd.len() + 1) * 2;
            let r = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                VALUE,
                REG_SZ.0,
                Some(cmd.as_ptr().cast()),
                bytes as u32,
            );
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED_KEY, VALUE);
            log(&format!("autostart on ({}): {cmd}", r.0));
        } else {
            let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE);
            log(&format!("autostart off ({})", r.0));
        }
    }
}

pub fn init_autostart() {
    if cfg!(debug_assertions) || dev() {
        return;
    }
    let marker = app_dir().join("autostart.init");
    if !marker.exists() {
        set_autostart(true);
        let _ = std::fs::write(marker, "1");
    } else if autostart_enabled() {
        set_autostart(true);
    }
}

pub fn com_init() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED
                | windows::Win32::System::Com::COINIT_DISABLE_OLE1DDE,
        );
    }
}

fn shell_open(file: &str, params: Option<&str>) -> bool {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let file = HSTRING::from(file);
    let params = params.map(HSTRING::from);
    let r = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &file,
            params
                .as_ref()
                .map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    r.0 as isize > 32
}

pub fn open_url(url: &str) {
    if !url.starts_with("https://") {
        log("refused to open a link that is not https");
        return;
    }
    let host = url[8..].split(['/', '?', '#']).next().unwrap_or("");
    let ok = shell_open(url, None);
    log(&format!(
        "open link on {host}: {}",
        if ok { "ok" } else { "failed" }
    ));
}

pub fn open_in_notepad(path: &std::path::Path) {
    let quoted = format!("\"{}\"", path.display());
    if !shell_open("notepad.exe", Some(&quoted)) {
        log("could not start notepad");
    }
}
