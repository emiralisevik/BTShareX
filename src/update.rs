//! Auto-update: checks GitHub releases and swaps in the new executable.
//!
//! Every release carries `BTShareX.exe.gz`. When a newer version is published it is downloaded
//! next to the running exe, the running exe is renamed to `BTShareX.exe.old` (Windows allows
//! renaming a running program) and the new one takes its place. The next start runs the new
//! version and deletes the `.old` file.

use crate::app::{Toast, UiHandle};
use crate::config::log;
use crate::i18n::{t, tf};
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Duration;

const API: &str = "https://api.github.com/repos/emiralisevik/BTShareX/releases/latest";
const ASSET: &str = "BTShareX.exe.gz";

/// Mirrors Settings → General → Update automatically.
pub static AUTO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Removes the previous version left behind by an update.
fn cleanup() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("exe.old"));
        let _ = std::fs::remove_file(exe.with_extension("exe.new"));
    }
}

/// Checks shortly after start, then every 6 hours, while `enabled()` says so.
pub fn spawn(ui: UiHandle, enabled: impl Fn() -> bool + Send + 'static) {
    std::thread::Builder::new()
        .name("updater".into())
        .spawn(move || {
            cleanup();
            std::thread::sleep(Duration::from_secs(20));
            loop {
                if enabled() {
                    match check_and_install() {
                        Ok(Some(v)) => {
                            log::info(&format!("Updated to {v}"));
                            ui.toast(Toast { title: tf("BTShareX {0} is ready", &[&v]), text: t("It will be used the next time BTShareX starts.").into(), ..Default::default() });
                            return;
                        }
                        Ok(None) => {}
                        Err(e) => log::warn(&format!("Update check failed: {e}")),
                    }
                }
                std::thread::sleep(Duration::from_secs(6 * 3600));
            }
        })
        .ok();
}

fn parse(v: &str) -> Vec<u32> {
    v.trim_start_matches(['v', 'V']).split(['.', '-']).map(|p| p.parse().unwrap_or(0)).collect()
}

fn check_and_install() -> Result<Option<String>, String> {
    let c = reqwest::blocking::Client::builder().user_agent(concat!("BTShareX/", env!("CARGO_PKG_VERSION"), " (updater)")).timeout(Duration::from_secs(120)).build().map_err(|e| e.to_string())?;
    let rel: serde_json::Value = c.get(API).send().and_then(|r| r.error_for_status()).and_then(|r| r.json()).map_err(|e| e.to_string())?;
    let tag = rel["tag_name"].as_str().unwrap_or_default().to_string();
    if rel["draft"].as_bool().unwrap_or(false) || rel["prerelease"].as_bool().unwrap_or(false) || parse(&tag) <= parse(env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    let url = rel["assets"].as_array().and_then(|a| a.iter().find(|x| x["name"] == ASSET)).and_then(|x| x["browser_download_url"].as_str()).ok_or("release has no update file")?.to_string();
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let new = exe.with_extension("exe.new");
    let old = exe.with_extension("exe.old");
    // download and unpack
    let resp = c.get(&url).send().and_then(|r| r.error_for_status()).map_err(|e| e.to_string())?;
    let mut decoder = flate2::read::GzDecoder::new(resp);
    let mut signature = [0u8; 2];
    decoder.read_exact(&mut signature).map_err(|e| e.to_string())?;
    if &signature != b"MZ" {
        return Err("downloaded file is not a Windows program".into());
    }
    let result = (|| {
        let mut file = std::fs::File::create(&new)?;
        file.write_all(&signature)?;
        let bytes = io::copy(&mut decoder, &mut file)? + signature.len() as u64;
        if bytes < 1_000_000 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "downloaded file is not a Windows program"));
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&new);
        return Err(e.to_string());
    }
    swap(&exe, &new, &old)?;
    Ok(Some(tag))
}

fn swap(exe: &Path, new: &Path, old: &Path) -> Result<(), String> {
    let _ = std::fs::remove_file(old);
    std::fs::rename(exe, old).map_err(|e| format!("cannot replace the program: {e}"))?;
    if let Err(e) = std::fs::rename(new, exe) {
        let _ = std::fs::rename(old, exe);
        return Err(format!("cannot install the update: {e}"));
    }
    Ok(())
}
