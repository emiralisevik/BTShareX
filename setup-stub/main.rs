#![windows_subsystem = "windows"]
//! BTShareX-Setup.exe = this stub + an appended XZ (LZMA2) compressed BTShareX.exe:
//!   [stub exe][payload][payload length: u64 LE]["BTSXPAY1"]
//! The stub unpacks BTShareX.exe into a temp folder and runs it with `--setup`
//! (the wizard lives in the app itself, so the setup file stays small).
//! Copyright (C) 2026 Emir Ali Sevik. GPL-3.0-or-later, see LICENSE.

use std::io::Cursor;
use std::path::PathBuf;
use std::process::Command;

const MAGIC: &[u8; 8] = b"BTSXPAY1";

fn message(text: &str) {
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, flags: u32) -> i32;
    }
    let w = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (t, c) = (w(text), w("BTShareX Setup"));
    unsafe {
        MessageBoxW(0, t.as_ptr(), c.as_ptr(), 0x10);
    }
}

fn run() -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let data = std::fs::read(&me).map_err(|e| e.to_string())?;
    if data.len() < 16 || &data[data.len() - 8..] != MAGIC {
        return Err("This setup file is incomplete or damaged. Please download it again.".into());
    }
    let len = u64::from_le_bytes(data[data.len() - 16..data.len() - 8].try_into().unwrap()) as usize;
    let start = data.len().checked_sub(16 + len).ok_or("Damaged setup file.")?;
    let mut exe = Vec::with_capacity(len * 3);
    lzma_rs::xz_decompress(&mut Cursor::new(&data[start..start + len]), &mut exe).map_err(|e| format!("Could not unpack: {e:?}"))?;
    let dir: PathBuf = std::env::temp_dir().join(format!("BTShareX-Setup-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.join("BTShareX.exe");
    std::fs::write(&target, &exe).map_err(|e| e.to_string())?;
    drop(exe);
    drop(data);
    let status = Command::new(&target).arg("--setup").status().map_err(|e| e.to_string());
    // clean up (the installed copy lives in the install folder)
    for _ in 0..10 {
        if std::fs::remove_dir_all(&dir).is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    status.map(|_| ())
}

fn main() {
    if let Err(e) = run() {
        message(&e);
    }
}
