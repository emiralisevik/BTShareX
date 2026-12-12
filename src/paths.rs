//! Application folders. Portable mode: if a file named `portable` (or folder
//! `BTShareX-Data`) exists next to the executable, everything is stored there.

use std::path::PathBuf;
use std::sync::OnceLock;

static ROOT: OnceLock<PathBuf> = OnceLock::new();

pub fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_else(|| PathBuf::from("."))
}

pub fn is_portable() -> bool {
    let d = exe_dir();
    d.join("portable").exists() || d.join("BTShareX-Data").is_dir()
}

pub fn data_dir() -> PathBuf {
    ROOT.get_or_init(|| {
        let p = if is_portable() {
            exe_dir().join("BTShareX-Data")
        } else {
            dirs::document_dir().unwrap_or_else(|| dirs::home_dir().unwrap_or_else(exe_dir)).join("BTShareX")
        };
        let _ = std::fs::create_dir_all(&p);
        p
    })
    .clone()
}

pub fn config_file() -> PathBuf {
    data_dir().join("Settings.json")
}

pub fn history_file() -> PathBuf {
    data_dir().join("History.jsonl")
}

pub fn default_screenshots_dir() -> PathBuf {
    data_dir().join("Screenshots")
}

pub fn logs_dir() -> PathBuf {
    let p = data_dir().join("Logs");
    let _ = std::fs::create_dir_all(&p);
    p
}

pub fn log_file() -> Option<PathBuf> {
    Some(logs_dir().join(format!("BTShareX-Log-{}.txt", chrono::Local::now().format("%Y-%m"))))
}

pub fn temp_dir() -> PathBuf {
    let p = std::env::temp_dir().join("BTShareX");
    let _ = std::fs::create_dir_all(&p);
    p
}

pub fn tools_dir() -> PathBuf {
    let p = data_dir().join("Tools");
    let _ = std::fs::create_dir_all(&p);
    p
}

/// Finds ffmpeg.exe: configured path, Tools folder, next to exe, then PATH.
pub fn find_ffmpeg(configured: &str) -> Option<PathBuf> {
    let c = configured.trim();
    if !c.is_empty() && PathBuf::from(c).is_file() {
        return Some(PathBuf::from(c));
    }
    for p in [tools_dir().join("ffmpeg.exe"), exe_dir().join("ffmpeg.exe")] {
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let p = dir.join("ffmpeg.exe");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Makes `name` safe as a Windows file name.
pub fn sanitize_file_name(name: &str) -> String {
    let mut s: String = name.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    s = s.trim().trim_end_matches('.').to_string();
    if s.is_empty() {
        s = "untitled".into();
    }
    s
}

/// Returns a path that does not exist yet by appending " (n)".
pub fn unique_path(p: PathBuf) -> PathBuf {
    if !p.exists() {
        return p;
    }
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|s| format!(".{}", s.to_string_lossy())).unwrap_or_default();
    let dir = p.parent().map(|d| d.to_path_buf()).unwrap_or_default();
    for i in 1..100000 {
        let c = dir.join(format!("{stem} ({i}){ext}"));
        if !c.exists() {
            return c;
        }
    }
    p
}

pub fn human_size(bytes: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", U[i])
    }
}
