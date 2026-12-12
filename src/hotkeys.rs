//! Global hotkeys via RegisterHotKey on a dedicated message thread. Works while the
//! UI is hidden in the tray and costs nothing while idle.

use crate::config::Hotkey;
use parking_lot::Mutex;
use std::sync::Arc;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_APP_RELOAD: u32 = WM_APP + 1;

pub struct HotkeyManager {
    thread_id: Arc<Mutex<u32>>,
    pending: Arc<Mutex<Vec<(u64, Hotkey)>>>,
    /// Workflow ids whose hotkey could not be registered (already used by another app).
    pub failed: Arc<Mutex<Vec<u64>>>,
}

impl HotkeyManager {
    pub fn start(on_hotkey: impl Fn(u64) + Send + 'static) -> Self {
        let thread_id = Arc::new(Mutex::new(0u32));
        let pending: Arc<Mutex<Vec<(u64, Hotkey)>>> = Arc::new(Mutex::new(Vec::new()));
        let failed = Arc::new(Mutex::new(Vec::new()));
        let (tid, pend, fail) = (thread_id.clone(), pending.clone(), failed.clone());
        let (ready_tx, ready_rx) = crossbeam_channel::bounded::<()>(1);
        std::thread::Builder::new()
            .name("hotkeys".into())
            .spawn(move || unsafe {
                *tid.lock() = GetCurrentThreadId();
                // make sure the thread has a message queue before anyone posts to it
                let mut msg = MSG::default();
                let _ = PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_NOREMOVE);
                let _ = ready_tx.send(());
                let mut registered: Vec<u64> = Vec::new();
                loop {
                    let r = GetMessageW(&mut msg, HWND::default(), 0, 0);
                    if r.0 <= 0 {
                        break;
                    }
                    match msg.message {
                        WM_HOTKEY => {
                            let idx = msg.wParam.0;
                            if let Some(&id) = registered.get(idx.wrapping_sub(1)) {
                                on_hotkey(id);
                            }
                        }
                        WM_APP_RELOAD => {
                            for i in 0..registered.len() {
                                let _ = UnregisterHotKey(HWND::default(), (i + 1) as i32);
                            }
                            registered.clear();
                            let list = pend.lock().clone();
                            let mut failed = Vec::new();
                            for (id, hk) in list {
                                if !hk.is_set() {
                                    continue;
                                }
                                let mut m = MOD_NOREPEAT;
                                if hk.ctrl {
                                    m |= MOD_CONTROL;
                                }
                                if hk.alt {
                                    m |= MOD_ALT;
                                }
                                if hk.shift {
                                    m |= MOD_SHIFT;
                                }
                                if hk.win {
                                    m |= MOD_WIN;
                                }
                                let slot = registered.len() + 1;
                                if RegisterHotKey(HWND::default(), slot as i32, m, hk.vk).is_ok() {
                                    registered.push(id);
                                } else {
                                    failed.push(id);
                                }
                            }
                            *fail.lock() = failed;
                        }
                        _ => {
                            let _ = TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                }
            })
            .ok();
        let _ = ready_rx.recv_timeout(std::time::Duration::from_secs(2));
        HotkeyManager { thread_id, pending, failed }
    }

    /// Replaces all registered hotkeys. Empty list = hotkeys disabled.
    pub fn set(&self, list: Vec<(u64, Hotkey)>) {
        *self.pending.lock() = list;
        let tid = *self.thread_id.lock();
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_APP_RELOAD, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// Polls the physical keyboard for a hotkey combination (used by the "press a key"
/// recorder in settings; catches PrintScreen and other keys egui does not report).
pub fn poll_pressed_hotkey() -> Option<Hotkey> {
    use crate::platform::key_down;
    let ctrl = key_down(0x11);
    let alt = key_down(0x12);
    let shift = key_down(0x10);
    let win = key_down(0x5B) || key_down(0x5C);
    for vk in 0x08..=0xFEu32 {
        if matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5 | 0x01..=0x07) {
            continue;
        }
        let state = unsafe { GetAsyncKeyState(vk as i32) } as u16;
        if state & 0x8001 != 0 && (state & 0x8000 != 0 || vk == 0x2C) {
            return Some(Hotkey { vk, ctrl, alt, shift, win });
        }
    }
    None
}
