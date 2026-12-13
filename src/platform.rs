//! Thin, safe wrappers over the Win32 APIs BTShareX needs: monitors, windows,
//! cursor, shell, clipboard file lists, startup registration, sounds, input.

#![allow(clippy::missing_safety_doc)]

use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn from_ltrb(l: i32, t: i32, r: i32, b: i32) -> Self {
        Rect { x: l, y: t, w: r - l, h: b - t }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && py >= self.y && px < self.right() && py < self.bottom()
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let l = self.x.max(o.x);
        let t = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        if r <= l || b <= t {
            Rect::default()
        } else {
            Rect::from_ltrb(l, t, r, b)
        }
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    pub fn area(&self) -> i64 {
        self.w.max(0) as i64 * self.h.max(0) as i64
    }
    fn from_win(r: RECT) -> Self {
        Rect::from_ltrb(r.left, r.top, r.right, r.bottom)
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn init_dpi_awareness() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

// ------------------------------------------------------------------ monitors

#[derive(Clone, Debug)]
pub struct Monitor {
    pub rect: Rect,
    pub work: Rect,
    pub primary: bool,
    pub name: String,
    pub scale: f32,
}

unsafe extern "system" fn enum_mon(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    let v = &mut *(data.0 as *mut Vec<Monitor>);
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(h, &mut mi as *mut _ as *mut MONITORINFO).as_bool() {
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let name = String::from_utf16_lossy(&mi.szDevice).trim_end_matches('\0').to_string();
        v.push(Monitor {
            rect: Rect::from_win(mi.monitorInfo.rcMonitor),
            work: Rect::from_win(mi.monitorInfo.rcWork),
            primary: mi.monitorInfo.dwFlags & 1 != 0,
            name,
            scale: dx as f32 / 96.0,
        });
    }
    TRUE
}

pub fn monitors() -> Vec<Monitor> {
    let mut v: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(HDC::default(), None, Some(enum_mon), LPARAM(&mut v as *mut _ as isize));
    }
    v.sort_by_key(|m| (!m.primary, m.rect.x, m.rect.y));
    v
}

pub fn virtual_screen() -> Rect {
    unsafe { Rect::new(GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) }
}

pub fn cursor_pos() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

pub fn monitor_at(x: i32, y: i32) -> Option<Monitor> {
    let mons = monitors();
    mons.iter().find(|m| m.rect.contains(x, y)).cloned().or_else(|| mons.into_iter().next())
}

// ------------------------------------------------------------------ windows

#[derive(Clone, Debug)]
pub struct WinInfo {
    pub hwnd: isize,
    pub title: String,
    pub class: String,
    pub rect: Rect,
    pub client: Rect,
    pub pid: u32,
    pub process: String,
    pub maximized: bool,
}

pub fn hwnd(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

pub fn window_title(h: isize) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd(h), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn window_class(h: isize) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd(h), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn process_name(pid: u32) -> String {
    process_path(pid).and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_string())).unwrap_or_default()
}

pub fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        r.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

/// Visible window bounds without the invisible resize borders (DWM extended frame).
/// Use the same outer bounds as SetWindowPos, including invisible resize borders.
pub fn outer_window_rect(h: isize) -> Rect {
    unsafe {
        let mut r = RECT::default();
        let _ = GetWindowRect(hwnd(h), &mut r);
        Rect::from_win(r)
    }
}

/// Convert the saved client size into the normal decorated window size at the target DPI.
pub fn main_window_frame(scale: f32) -> (i32, i32) {
    let mut r = RECT::default();
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut r, WS_OVERLAPPEDWINDOW, false, WS_EX_APPWINDOW, (96.0 * scale).round() as u32);
    }
    (r.right - r.left, r.bottom - r.top)
}

pub fn window_rect(h: isize) -> Rect {
    unsafe {
        let mut r = RECT::default();
        if DwmGetWindowAttribute(hwnd(h), DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut c_void, std::mem::size_of::<RECT>() as u32).is_ok() {
            return Rect::from_win(r);
        }
        let _ = GetWindowRect(hwnd(h), &mut r);
        Rect::from_win(r)
    }
}

pub fn client_rect(h: isize) -> Rect {
    unsafe {
        let mut r = RECT::default();
        let _ = GetClientRect(hwnd(h), &mut r);
        let mut p = POINT { x: 0, y: 0 };
        let _ = ClientToScreen(hwnd(h), &mut p);
        Rect::new(p.x, p.y, r.right - r.left, r.bottom - r.top)
    }
}

fn is_cloaked(h: HWND) -> bool {
    let mut c: u32 = 0;
    unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut c as *mut _ as *mut c_void, 4).is_ok() && c != 0 }
}

pub fn window_info(h: isize) -> WinInfo {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd(h), Some(&mut pid));
    }
    WinInfo {
        hwnd: h,
        title: window_title(h),
        class: window_class(h),
        rect: window_rect(h),
        client: client_rect(h),
        pid,
        process: process_name(pid),
        maximized: unsafe { IsZoomed(hwnd(h)).as_bool() },
    }
}

unsafe extern "system" fn enum_win(h: HWND, data: LPARAM) -> BOOL {
    let v = &mut *(data.0 as *mut Vec<isize>);
    v.push(h.0 as isize);
    TRUE
}

/// Visible top-level windows in Z order (front first), excluding our own process.
pub fn visible_windows() -> Vec<WinInfo> {
    let mut hs: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(enum_win), LPARAM(&mut hs as *mut _ as isize));
    }
    let me = std::process::id();
    let mut out = Vec::new();
    for h in hs {
        let w = hwnd(h);
        unsafe {
            if !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() || is_cloaked(w) {
                continue;
            }
            let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOOLWINDOW.0 != 0 && GetWindowTextLengthW(w) == 0 {
                continue;
            }
        }
        let info = window_info(h);
        if info.pid == me || info.rect.w < 8 || info.rect.h < 8 {
            continue;
        }
        if info.class == "Progman" || info.class == "WorkerW" {
            continue;
        }
        out.push(info);
    }
    out
}

/// Child controls of a window (for "snap to controls" in region capture).
pub fn child_rects(parent: isize) -> Vec<Rect> {
    unsafe extern "system" fn cb(h: HWND, data: LPARAM) -> BOOL {
        let v = &mut *(data.0 as *mut Vec<Rect>);
        if IsWindowVisible(h).as_bool() {
            let mut r = RECT::default();
            if GetWindowRect(h, &mut r).is_ok() && r.right - r.left > 4 && r.bottom - r.top > 4 {
                v.push(Rect::from_win(r));
            }
        }
        TRUE
    }
    let mut v: Vec<Rect> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(hwnd(parent), Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

pub fn foreground_window() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}

pub fn activate_window(h: isize) {
    unsafe {
        let w = hwnd(h);
        if IsIconic(w).as_bool() {
            let _ = ShowWindow(w, SW_RESTORE);
        }
        let _ = SetForegroundWindow(w);
    }
}

pub fn find_window_by_title(part: &str) -> Option<isize> {
    let p = part.to_lowercase();
    visible_windows().into_iter().find(|w| w.title.to_lowercase().contains(&p)).map(|w| w.hwnd)
}

pub fn find_window_exact(title: &str) -> Option<isize> {
    let t = wide(title);
    unsafe { FindWindowW(PCWSTR::null(), PCWSTR(t.as_ptr())).ok().filter(|h| !h.0.is_null()).map(|h| h.0 as isize) }
}

pub fn is_topmost(h: isize) -> bool {
    unsafe { GetWindowLongPtrW(hwnd(h), GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
}

pub fn toggle_topmost(h: isize) -> bool {
    let top = !is_topmost(h);
    unsafe {
        let _ = SetWindowPos(hwnd(h), if top { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    top
}

/// Removes caption/borders and stretches the window over its monitor (borderless windowed).
pub fn make_borderless(h: isize) {
    unsafe {
        let w = hwnd(h);
        let style = GetWindowLongPtrW(w, GWL_STYLE) as u32;
        let nstyle = style & !(WS_CAPTION.0 | WS_THICKFRAME.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0 | WS_SYSMENU.0);
        SetWindowLongPtrW(w, GWL_STYLE, nstyle as isize);
        let r = window_rect(h);
        let m = monitor_at(r.x + r.w / 2, r.y + r.h / 2).map(|m| m.rect).unwrap_or(r);
        let _ = SetWindowPos(w, HWND::default(), m.x, m.y, m.w, m.h, SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOOWNERZORDER);
    }
}

pub fn set_window_rect(h: isize, r: Rect, topmost: bool, show: bool) {
    unsafe {
        let mut f = SWP_NOACTIVATE;
        if show {
            f |= SWP_SHOWWINDOW;
        }
        let _ = SetWindowPos(hwnd(h), if topmost { HWND_TOPMOST } else { HWND::default() }, r.x, r.y, r.w, r.h, if topmost { f } else { f | SWP_NOZORDER });
    }
}

/// Hide/show a window from the taskbar and Alt+Tab (used for "minimize to tray").
pub fn set_tool_window(h: isize, tool: bool, rect: Option<Rect>) {
    unsafe {
        let w = hwnd(h);
        let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
        let nex = if tool { (ex | WS_EX_TOOLWINDOW.0) & !WS_EX_APPWINDOW.0 } else { (ex & !WS_EX_TOOLWINDOW.0) | WS_EX_APPWINDOW.0 };
        if nex != ex {
            let vis = IsWindowVisible(w).as_bool();
            if vis {
                let _ = ShowWindow(w, SW_HIDE);
            }
            SetWindowLongPtrW(w, GWL_EXSTYLE, nex as isize);
            if vis && rect.is_none() {
                let _ = ShowWindow(w, SW_SHOWNOACTIVATE);
            }
        }
    }
    if let Some(rect) = rect {
        set_window_rect(h, rect, false, true);
    }
}

pub fn set_exclude_from_capture(h: isize, exclude: bool) {
    unsafe {
        let _ = SetWindowDisplayAffinity(hwnd(h), if exclude { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE });
    }
}

/// True while Windows itself would hold back notifications: a fullscreen game (Direct3D
/// exclusive or borderless), presentation mode, or "do not disturb" / quiet hours.
/// (A maximized window with an auto-hidden taskbar is NOT treated as fullscreen.)
pub fn foreground_is_fullscreen() -> bool {
    unsafe {
        match SHQueryUserNotificationState() {
            Ok(state) => matches!(state, QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE | QUNS_QUIET_TIME),
            Err(_) => false,
        }
    }
}

// ------------------------------------------------------------------ shell

fn shell_exec(verb: &str, file: &str, params: &str) -> bool {
    let v = wide(verb);
    let f = wide(file);
    let p = wide(params);
    unsafe {
        let r = ShellExecuteW(HWND::default(), PCWSTR(v.as_ptr()), PCWSTR(f.as_ptr()), if params.is_empty() { PCWSTR::null() } else { PCWSTR(p.as_ptr()) }, PCWSTR::null(), SW_SHOWNORMAL);
        r.0 as isize > 32
    }
}

pub fn open_url(url: &str) {
    if !shell_exec("open", url, "") {
        crate::config::log::warn(&format!("Could not open {url}"));
    }
}

pub fn open_path(p: &Path) {
    open_url(&p.display().to_string());
}

pub fn show_in_explorer(p: &Path) {
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", p.display())).spawn();
}

pub fn print_file(p: &Path) -> bool {
    shell_exec("print", &p.display().to_string(), "")
}

// ------------------------------------------------------------------ clipboard file lists

/// Puts a list of files on the clipboard (CF_HDROP) so they can be pasted in Explorer/chat apps.
pub fn clipboard_set_files(paths: &[PathBuf]) -> Result<(), String> {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    let mut list: Vec<u16> = Vec::new();
    for p in paths {
        list.extend(p.display().to_string().encode_utf16());
        list.push(0);
    }
    list.push(0);
    let header = std::mem::size_of::<DROPFILES>();
    let total = header + list.len() * 2;
    unsafe {
        let hg = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total).map_err(|e| e.to_string())?;
        let ptr = GlobalLock(hg) as *mut u8;
        if ptr.is_null() {
            return Err("GlobalLock failed".into());
        }
        let df = ptr as *mut DROPFILES;
        (*df).pFiles = header as u32;
        (*df).fWide = TRUE;
        std::ptr::copy_nonoverlapping(list.as_ptr() as *const u8, ptr.add(header), list.len() * 2);
        let _ = GlobalUnlock(hg);
        let mut opened = false;
        for _ in 0..10 {
            if OpenClipboard(HWND::default()).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        if !opened {
            return Err("Clipboard is busy".into());
        }
        let _ = EmptyClipboard();
        let r = SetClipboardData(15 /* CF_HDROP */, HANDLE(hg.0));
        let _ = CloseClipboard();
        r.map(|_| ()).map_err(|e| e.to_string())
    }
}

/// Files currently on the clipboard (copied in Explorer).
pub fn clipboard_get_files() -> Vec<PathBuf> {
    use windows::Win32::System::DataExchange::*;
    let mut out = Vec::new();
    unsafe {
        if IsClipboardFormatAvailable(15).is_err() {
            return out;
        }
        if OpenClipboard(HWND::default()).is_err() {
            return out;
        }
        if let Ok(h) = GetClipboardData(15) {
            let hd = HDROP(h.0);
            let n = DragQueryFileW(hd, 0xFFFF_FFFF, None);
            for i in 0..n {
                let mut buf = [0u16; 1024];
                let len = DragQueryFileW(hd, i, Some(&mut buf));
                out.push(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])));
            }
        }
        let _ = CloseClipboard();
    }
    out
}

// ------------------------------------------------------------------ misc

pub fn vk_name(vk: u32) -> String {
    match vk {
        0x2C => return "PrintScreen".into(),
        0x13 => return "Pause".into(),
        0x21 => return "Page Up".into(),
        0x22 => return "Page Down".into(),
        0x23 => return "End".into(),
        0x24 => return "Home".into(),
        0x25 => return "Left".into(),
        0x26 => return "Up".into(),
        0x27 => return "Right".into(),
        0x28 => return "Down".into(),
        0x2D => return "Insert".into(),
        0x2E => return "Delete".into(),
        0x70..=0x87 => return format!("F{}", vk - 0x6F),
        0x30..=0x39 | 0x41..=0x5A => return ((vk as u8) as char).to_string(),
        0x60..=0x69 => return format!("Num {}", vk - 0x60),
        _ => {}
    }
    unsafe {
        let sc = MapVirtualKeyW(vk, MAPVK_VK_TO_VSC);
        let mut buf = [0u16; 64];
        let n = GetKeyNameTextW((sc << 16) as i32, &mut buf);
        if n > 0 {
            return String::from_utf16_lossy(&buf[..n as usize]);
        }
    }
    format!("Key {vk:#x}")
}

/// Sends mouse wheel ticks (negative = scroll down) at the current cursor position.
pub fn send_wheel(ticks: i32) {
    unsafe {
        let mut inp = INPUT { r#type: INPUT_MOUSE, ..Default::default() };
        inp.Anonymous.mi = MOUSEINPUT { mouseData: (ticks * 120) as u32, dwFlags: MOUSEEVENTF_WHEEL, ..Default::default() };
        SendInput(&[inp], std::mem::size_of::<INPUT>() as i32);
    }
}

pub fn set_cursor_pos(x: i32, y: i32) {
    unsafe {
        let _ = SetCursorPos(x, y);
    }
}

pub fn send_key(vk: u16) {
    unsafe {
        let mut down = INPUT { r#type: INPUT_KEYBOARD, ..Default::default() };
        down.Anonymous.ki = KEYBDINPUT { wVk: VIRTUAL_KEY(vk), ..Default::default() };
        let mut up = down;
        up.Anonymous.ki.dwFlags = KEYEVENTF_KEYUP;
        SendInput(&[down, up], std::mem::size_of::<INPUT>() as i32);
    }
}

pub fn key_down(vk: i32) -> bool {
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

/// Run-at-startup registration (HKCU Run key).
pub fn set_run_at_startup(enable: bool) {
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let mut c = std::process::Command::new("reg");
    if enable {
        c.args(["add", key, "/v", "BTShareX", "/t", "REG_SZ", "/d", &format!("\"{exe}\" -silent"), "/f"]);
    } else {
        c.args(["delete", key, "/v", "BTShareX", "/f"]);
    }
    let _ = c.creation_flags(CREATE_NO_WINDOW).output();
}

/// Plays a short synthesized sound asynchronously (no sound files needed).
pub fn play_sound(kind: SoundKind) {
    use std::sync::OnceLock;
    use windows::Win32::Media::Audio::*;
    static SOUNDS: OnceLock<[Vec<u8>; 4]> = OnceLock::new();
    let s = SOUNDS.get_or_init(|| [synth(&[(1800.0, 0.025), (900.0, 0.04)], 0.35), synth(&[(660.0, 0.06), (990.0, 0.08)], 0.25), synth(&[(880.0, 0.07)], 0.25), synth(&[(520.0, 0.08), (390.0, 0.1)], 0.25)]);
    let data = &s[kind as usize];
    unsafe {
        let _ = PlaySoundW(PCWSTR(data.as_ptr() as *const u16), HMODULE::default(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

#[derive(Clone, Copy)]
pub enum SoundKind {
    Capture = 0,
    TaskDone = 1,
    RecordStart = 2,
    Error = 3,
}

fn synth(tones: &[(f32, f32)], vol: f32) -> Vec<u8> {
    let rate = 22050u32;
    let mut samples: Vec<i16> = Vec::new();
    for &(freq, dur) in tones {
        let n = (rate as f32 * dur) as usize;
        for i in 0..n {
            let t = i as f32 / rate as f32;
            let env = (1.0 - i as f32 / n as f32).powf(1.5) * (i as f32 / 40.0).min(1.0);
            samples.push(((t * freq * std::f32::consts::TAU).sin() * env * vol * 32767.0) as i16);
        }
    }
    let data_len = samples.len() as u32 * 2;
    let mut w = Vec::with_capacity(44 + data_len as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data_len).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        w.extend_from_slice(&s.to_le_bytes());
    }
    w
}

// ------------------------------------------------------------------ single instance

const PIPE_NAME: PCWSTR = w!(r"\\.\pipe\BTShareX-Instance");

/// Returns true if this is the first instance (holds a named mutex for process lifetime).
pub fn acquire_single_instance() -> bool {
    unsafe {
        match CreateMutexW(None, false, w!("Local\\BTShareX-SingleInstance-Mutex")) {
            Ok(h) if GetLastError() == ERROR_ALREADY_EXISTS => {
                let _ = CloseHandle(h);
                false
            }
            // The first instance keeps the named object alive until process exit.
            _ => true,
        }
    }
}

/// Forwards command line arguments to the running instance.
pub fn send_to_running_instance(args: &[String]) -> bool {
    use std::time::{Duration, Instant};
    use windows::Win32::Storage::FileSystem::{CreateFileW, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_WRITE, FILE_SHARE_MODE, OPEN_EXISTING};
    use windows::Win32::System::Pipes::{GetNamedPipeServerProcessId, WaitNamedPipeW};

    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let pipe = unsafe { CreateFileW(PIPE_NAME, FILE_GENERIC_WRITE.0, FILE_SHARE_MODE(0), None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None) };
        match pipe {
            Ok(pipe) => {
                let data;
                let msg = if args.is_empty() { b"[]".as_slice() } else {
                    data = serde_json::to_vec(args).unwrap_or_default();
                    &data
                };
                let mut pid = 0;
                let mut written = 0;
                let result = unsafe {
                    if GetNamedPipeServerProcessId(pipe, &mut pid).is_ok() {
                        let _ = AllowSetForegroundWindow(pid);
                    }
                    let result = WriteFile(pipe, Some(msg), Some(&mut written), None);
                    let _ = CloseHandle(pipe);
                    result
                };
                return result.is_ok() && written as usize == msg.len();
            }
            Err(e) if e.code() == ERROR_PIPE_BUSY.to_hresult() => {
                if !unsafe { WaitNamedPipeW(PIPE_NAME, 10) }.as_bool() {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
        if Instant::now() >= deadline {
            return false;
        }
    }
}

/// Listens for argument lists from later instances; calls `on_args` on a background thread.
pub fn listen_for_instances(on_args: impl Fn(Vec<String>) + Send + 'static) {
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::Pipes::*;
    std::thread::Builder::new()
        .name("instance-pipe".into())
        .spawn(move || loop {
            let h = unsafe { CreateNamedPipeW(PIPE_NAME, PIPE_ACCESS_INBOUND, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT, 1, 0, 65536, 0, None) };
            if h.is_invalid() {
                std::thread::sleep(std::time::Duration::from_secs(1));
                continue;
            }
            unsafe {
                loop {
                    if let Err(e) = ConnectNamedPipe(h, None) {
                        if e.code() != ERROR_PIPE_CONNECTED.to_hresult() {
                            break;
                        }
                    }
                    let mut data = Vec::new();
                    let mut buf = [0u8; 4096];
                    loop {
                        let mut read = 0u32;
                        if ReadFile(h, Some(&mut buf), Some(&mut read), None).is_err() || read == 0 {
                            break;
                        }
                        data.extend_from_slice(&buf[..read as usize]);
                    }
                    let _ = DisconnectNamedPipe(h);
                    if let Ok(args) = serde_json::from_slice::<Vec<String>>(&data) {
                        on_args(args);
                    }
                }
                let _ = CloseHandle(h);
            }
        })
        .ok();
}

/// Sets whole-window opacity (0-255) using a layered window.
pub fn set_window_opacity(h: isize, alpha: u8) {
    unsafe {
        let w = hwnd(h);
        let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
        if ex & WS_EX_LAYERED.0 == 0 {
            SetWindowLongPtrW(w, GWL_EXSTYLE, (ex | WS_EX_LAYERED.0) as isize);
        }
        let _ = SetLayeredWindowAttributes(w, COLORREF(0), alpha, LWA_ALPHA);
    }
}

/// Basic style information for the window inspector.
pub fn window_styles(h: isize) -> (u32, u32) {
    unsafe { (GetWindowLongPtrW(hwnd(h), GWL_STYLE) as u32, GetWindowLongPtrW(hwnd(h), GWL_EXSTYLE) as u32) }
}

pub fn window_at_point(x: i32, y: i32) -> isize {
    unsafe {
        let w = WindowFromPoint(POINT { x, y });
        let top = GetAncestor(w, GA_ROOT);
        if top.0.is_null() { w.0 as isize } else { top.0 as isize }
    }
}

/// Moves a file to the Recycle Bin (undoable delete).
pub fn recycle(p: &Path) -> Result<(), String> {
    let mut from: Vec<u16> = p.display().to_string().encode_utf16().collect();
    from.extend([0, 0]);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_SILENT.0 | FOF_NOERRORUI.0) as u16,
        ..Default::default()
    };
    let r = unsafe { SHFileOperationW(&mut op) };
    if r == 0 {
        Ok(())
    } else {
        Err(format!("Could not move to the Recycle Bin (code {r})"))
    }
}

/// Maps a file read-only into memory for the life of the process.
pub fn map_file_readonly(path: &Path) -> Option<(*const u8, usize)> {
    use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_SHARE_READ, OPEN_EXISTING};
    use windows::Win32::System::Memory::{CreateFileMappingW, MapViewOfFile, FILE_MAP_READ, PAGE_READONLY};
    let len = std::fs::metadata(path).ok()?.len() as usize;
    if len == 0 {
        return None;
    }
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let file = CreateFileW(PCWSTR(wide.as_ptr()), FILE_GENERIC_READ.0, FILE_SHARE_READ, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None).ok()?;
        let map = CreateFileMappingW(file, None, PAGE_READONLY, 0, 0, PCWSTR::null());
        let _ = windows::Win32::Foundation::CloseHandle(file);
        let map = map.ok()?;
        let view = MapViewOfFile(map, FILE_MAP_READ, 0, 0, 0);
        let _ = windows::Win32::Foundation::CloseHandle(map);
        if view.Value.is_null() {
            return None;
        }
        Some((view.Value as *const u8, len))
    }
}

/// Hands pages the process isn't using back to Windows (they're reloaded on demand).
pub fn trim_memory() {
    unsafe {
        let _ = windows::Win32::System::ProcessStatus::K32EmptyWorkingSet(windows::Win32::System::Threading::GetCurrentProcess());
    }
}
