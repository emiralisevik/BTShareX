//! GitHub release downloads and in-place executable replacement.

use crate::app::{Toast, UiHandle};
use crate::config::log;
use crate::i18n::{t, tf};
use parking_lot::Mutex;
use reqwest::blocking::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::windows::{ffi::OsStrExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{ReplaceFileW, REPLACE_FILE_FLAGS};

const API: &str = "https://api.github.com/repos/emiralisevik/BTShareX/releases";
const DOWNLOAD: &str = "https://github.com/emiralisevik/BTShareX/releases/download";
const GZIP: &str = "BTShareX.exe.gz";
const PORTABLE: &str = "BTShareX-Portable.zip";
const MAX_BYTES: u64 = 128 * 1024 * 1024;
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Mirrors Settings → General → Update automatically.
pub static AUTO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

#[derive(Default)]
enum UpdateState {
    #[default]
    Idle,
    Working,
    Installed(String),
}

static STATE: Mutex<UpdateState> = Mutex::new(UpdateState::Idle);

/// Serializes both auto-updates and manual switches, including the preparation phase.
struct Reservation;

impl Reservation {
    fn new() -> Result<Self, String> {
        let mut state = STATE.lock();
        match &*state {
            UpdateState::Idle => {
                *state = UpdateState::Working;
                Ok(Self)
            }
            UpdateState::Working => Err(t("Another version operation is in progress. Try again shortly.").into()),
            UpdateState::Installed(_) => Err(t("A version is already ready for the next launch.").into()),
        }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut state = STATE.lock();
        if matches!(*state, UpdateState::Working) {
            *state = UpdateState::Idle;
        }
    }
}

pub fn installed_for_next_launch() -> Option<String> {
    match &*STATE.lock() {
        UpdateState::Installed(tag) => Some(tag.clone()),
        _ => None,
    }
}

/// Removes temporary files left behind by a previous process.
fn cleanup() {
    let (Ok(_reservation), Ok(exe)) = (Reservation::new(), std::env::current_exe()) else {
        return;
    };
    for extension in ["exe.old", "exe.new", "exe.download"] {
        let _ = fs::remove_file(exe.with_extension(extension));
    }
}

/// Checks shortly after start, then every 6 hours, while the updater is enabled.
pub fn spawn(ui: UiHandle, enabled: impl Fn() -> bool + Send + 'static) {
    std::thread::Builder::new()
        .name("updater".into())
        .spawn(move || {
            cleanup();
            std::thread::sleep(Duration::from_secs(20));
            loop {
                if enabled() {
                    match check_and_install(&enabled) {
                        Ok(Some(v)) => {
                            log::info(&format!("Updated to {v}"));
                            ui.toast(Toast {
                                title: tf("BTShareX {0} is ready", &[&v]),
                                text: t("It will be used the next time BTShareX starts.").into(),
                                ..Default::default()
                            });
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

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    name: Option<String>,
    draft: bool,
    prerelease: bool,
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    size: u64,
    digest: Option<String>,
    browser_download_url: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Package {
    Gzip,
    Portable,
}

impl Package {
    fn name(self) -> &'static str {
        match self {
            Self::Gzip => GZIP,
            Self::Portable => PORTABLE,
        }
    }
}

#[derive(Clone)]
struct Asset {
    package: Package,
    url: String,
    size: u64,
    digest: Option<[u8; 32]>,
}

#[derive(Clone)]
pub struct Release {
    pub tag: String,
    pub name: String,
    pub prerelease: bool,
    version: [u32; 3],
    asset: Asset,
}

impl Release {
    pub fn compare_to_current(&self) -> Ordering {
        self.version.cmp(&version(CURRENT).unwrap()).then_with(|| {
            if self.prerelease {
                Ordering::Less
            } else {
                Ordering::Equal
            }
        })
    }

    /// Keep a test build or rollback selected until the user re-enables auto-updates.
    pub fn pause_auto_updates(&self) -> bool {
        self.prerelease || self.compare_to_current() == Ordering::Less
    }
}

fn version(tag: &str) -> Option<[u32; 3]> {
    if tag.is_empty() || tag.len() > 96 ||
        !tag.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'+'))
    {
        return None;
    }
    let numeric = tag.trim_start_matches(['v', 'V']).split(['-', '+']).next()?;
    let mut parts = numeric.split('.');
    let result = [parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?];
    parts.next().is_none().then_some(result)
}

fn parse_digest(digest: &str) -> Option<[u8; 32]> {
    let mut bytes = [0; 32];
    hex::decode_to_slice(digest.strip_prefix("sha256:")?, &mut bytes).ok()?;
    Some(bytes)
}

impl GitHubRelease {
    fn asset(&self, package: Package, require_digest: bool) -> Option<Asset> {
        let asset = self.assets.iter().find(|asset| asset.name == package.name())?;
        let expected_url = format!("{DOWNLOAD}/{}/{}", self.tag_name, package.name());
        if asset.browser_download_url != expected_url || !(1..=MAX_BYTES).contains(&asset.size) {
            return None;
        }
        let digest = match &asset.digest {
            Some(digest) => Some(parse_digest(digest)?),
            None if require_digest => return None,
            None => None,
        };
        Some(Asset { package, url: expected_url, size: asset.size, digest })
    }

    fn published(self, manual: bool) -> Option<Release> {
        if self.draft {
            return None;
        }
        let version = version(&self.tag_name)?;
        let asset = self.asset(Package::Gzip, manual).or_else(|| {
            manual.then(|| self.asset(Package::Portable, true)).flatten()
        })?;
        let name = self.name.filter(|name| !name.trim().is_empty()).unwrap_or_else(|| self.tag_name.clone());
        Some(Release { tag: self.tag_name, name, prerelease: self.prerelease, version, asset })
    }
}

fn client() -> Result<Client, String> {
    Client::builder()
        .user_agent(concat!("BTShareX/", env!("CARGO_PKG_VERSION"), " (updater)"))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(120))
        .redirect(reqwest::redirect::Policy::custom(|redirect| {
            let url = redirect.url();
            let valid = url.scheme() == "https"
                && url.port().is_none()
                && url.username().is_empty()
                && url.password().is_none()
                && matches!(url.host_str(), Some("github.com" | "api.github.com" | "release-assets.githubusercontent.com" | "objects.githubusercontent.com" | "github-releases.githubusercontent.com"));
            if valid && redirect.previous().len() <= 5 {
                redirect.follow()
            } else {
                redirect.error("Unexpected GitHub release redirect")
            }
        }))
        .build()
        .map_err(|e| e.to_string())
}

pub fn releases() -> Result<Vec<Release>, String> {
    let client = client()?;
    let mut releases = Vec::new();
    for page in 1.. {
        let response: Vec<GitHubRelease> = client.get(API)
            .query(&[("per_page", 100), ("page", page)])
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json())
            .map_err(|e| e.without_url().to_string())?;
        let last = response.len() < 100;
        releases.extend(response.into_iter().filter_map(|release| release.published(true)));
        if last {
            break;
        }
    }
    Ok(releases)
}

fn check_and_install(enabled: &impl Fn() -> bool) -> Result<Option<String>, String> {
    let Ok(reservation) = Reservation::new() else {
        return Ok(None);
    };
    let client = client()?;
    let release: GitHubRelease = client.get(format!("{API}/latest")).send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.json())
        .map_err(|e| e.without_url().to_string())?;
    if release.draft || release.prerelease ||
        !matches!(version(&release.tag_name), Some(v) if v > version(CURRENT).unwrap())
    {
        return Ok(None);
    }
    let release = release.published(false).ok_or("Release has no supported update file")?;
    let prepared = prepare(&client, release, reservation)?;
    if !enabled() {
        return Ok(None);
    }
    prepared.install().map(Some)
}

/// Kept on the UI side until the user chooses to install this verified download.
pub struct PreparedUpdate {
    pub release: Release,
    exe: PathBuf,
    replacement: ScratchFile,
    _reservation: Reservation,
}

impl PreparedUpdate {
    pub fn install(self) -> Result<String, String> {
        let backup = self.exe.with_extension("exe.old");
        replace_exe(&self.exe, &self.replacement.0, &backup)?;
        let tag = self.release.tag.clone();
        *STATE.lock() = UpdateState::Installed(tag.clone());
        Ok(tag)
    }
}

struct ScratchFile(PathBuf);

impl ScratchFile {
    fn create(path: PathBuf) -> io::Result<(Self, File)> {
        let file = File::options().write(true).create_new(true).open(&path)?;
        Ok((Self(path), file))
    }
}

impl Drop for ScratchFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub fn prepare_release(release: Release) -> Result<PreparedUpdate, String> {
    let reservation = Reservation::new()?;
    prepare(&client()?, release, reservation)
}

fn prepare(client: &Client, release: Release, reservation: Reservation) -> Result<PreparedUpdate, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let download = download_archive(client, &release.asset, exe.with_extension("exe.download"))?;
    let (replacement, mut output) = ScratchFile::create(exe.with_extension("exe.new")).map_err(|e| e.to_string())?;
    match release.asset.package {
        Package::Gzip => {
            let archive = File::open(&download.0).map_err(|e| e.to_string())?;
            copy_executable(flate2::read::GzDecoder::new(archive), &mut output)?;
        }
        Package::Portable => extract_portable(&download.0, &mut output)?,
    }
    output.sync_all().map_err(|e| e.to_string())?;
    drop(output);
    validate_executable(&replacement.0).map_err(|e| e.to_string())?;
    Ok(PreparedUpdate { release, exe, replacement, _reservation: reservation })
}

fn download_archive(client: &Client, asset: &Asset, path: PathBuf) -> Result<ScratchFile, String> {
    let response = client.get(&asset.url).send().and_then(|r| r.error_for_status())
        .map_err(|e| e.without_url().to_string())?;
    let (scratch, mut file) = ScratchFile::create(path).map_err(|e| e.to_string())?;
    let mut stream = response.take(asset.size + 1);
    let mut buffer = [0u8; 64 * 1024];
    let mut length = 0u64;
    let mut sha = Sha256::new();
    loop {
        let count = stream.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        length += count as u64;
        file.write_all(&buffer[..count]).map_err(|e| e.to_string())?;
        sha.update(&buffer[..count]);
    }
    let digest: [u8; 32] = sha.finalize().into();
    if length != asset.size || asset.digest.is_some_and(|expected| digest != expected) {
        return Err(t("Download verification failed. The installed version was not changed.").into());
    }
    Ok(scratch)
}

fn copy_executable(source: impl Read, output: &mut File) -> Result<(), String> {
    let size = io::copy(&mut source.take(MAX_BYTES + 1), output).map_err(|e| e.to_string())?;
    if size > MAX_BYTES {
        return Err(t("The downloaded executable is too large.").into());
    }
    Ok(())
}

fn extract_portable(path: &Path, output: &mut File) -> Result<(), String> {
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;

    // Extract just the app executable from older official portable archives.
    let mut system = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(Some(&mut system)) } as usize;
    if len == 0 || len >= system.len() {
        return Err(t("Could not locate Windows tar.exe.").into());
    }
    use std::os::windows::ffi::OsStringExt;
    let tar = PathBuf::from(std::ffi::OsString::from_wide(&system[..len])).join("tar.exe");
    let mut child = Command::new(tar)
        .arg("-xOf")
        .arg(path)
        .arg("BTShareX/BTShareX.exe")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .creation_flags(crate::platform::CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Could not extract the portable release: {e}"))?;
    let result = copy_executable(child.stdout.take().expect("piped standard output"), output);
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    result?;
    if !status.success() {
        return Err(t("The portable archive could not be extracted.").into());
    }
    Ok(())
}

fn validate_executable(path: &Path) -> io::Result<()> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "The release does not contain a valid BTShareX executable");
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos)?;
    let pe_offset = u32::from_le_bytes(dos[60..64].try_into().unwrap()) as u64;
    if &dos[..2] != b"MZ" || pe_offset < 64 || pe_offset + 94 > len {
        return Err(invalid());
    }
    file.seek(SeekFrom::Start(pe_offset))?;
    let mut pe = [0u8; 94];
    file.read_exact(&mut pe)?;
    let characteristics = u16::from_le_bytes([pe[22], pe[23]]);
    if &pe[..6] != b"PE\0\0\x64\x86" ||
        characteristics & 0x2002 != 0x0002 ||
        &pe[24..26] != b"\x0b\x02" ||
        &pe[92..94] != b"\x02\0"
    {
        return Err(invalid());
    }
    Ok(())
}

fn replace_exe(exe: &Path, replacement: &Path, backup: &Path) -> Result<(), String> {
    let wide = |path: &Path| path.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (a, b, c) = (wide(exe), wide(replacement), wide(backup));
    let result = unsafe {
        ReplaceFileW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr()), PCWSTR(c.as_ptr()), REPLACE_FILE_FLAGS(0), None, None)
    };
    if let Err(e) = result {
        if e.code() == windows::Win32::Foundation::ERROR_UNABLE_TO_MOVE_REPLACEMENT_2.to_hresult() {
            if let Err(restore) = fs::rename(backup, exe) {
                return Err(format!("Could not replace the program ({e}) or restore it ({restore}). The original is at {}", backup.display()));
            }
        }
        return Err(format!("Could not replace the program: {e}"));
    }
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_selection_rejects_unverified_and_unexpected_assets() {
        let mut release = GitHubRelease {
            tag_name: "v1.0.2".into(),
            name: None,
            draft: false,
            prerelease: false,
            assets: vec![GitHubAsset {
                name: GZIP.into(),
                size: 10,
                digest: None,
                browser_download_url: format!("{DOWNLOAD}/v1.0.2/{GZIP}"),
            }],
        };
        assert!(release.asset(Package::Gzip, true).is_none());
        release.assets[0].digest = Some(format!("sha256:{}", "ab".repeat(32)));
        assert!(release.asset(Package::Gzip, true).is_some());
        release.assets[0].browser_download_url = format!("{DOWNLOAD}/v1.0.1/{GZIP}");
        assert!(release.asset(Package::Gzip, true).is_none());
    }

    #[test]
    #[ignore = "downloads two official release packages from GitHub"]
    fn verify_release_formats_without_installing() {
        let list = releases().unwrap();
        for tag in ["v1.0.1", "v1.0.2"] {
            let release = list.iter().find(|r| r.tag == tag).unwrap();
            let update = prepare_release(release.clone()).unwrap();
            assert!(update.replacement.0.exists());
            let path = update.replacement.0.clone();
            drop(update);
            assert!(!path.exists());
        }
    }
}
