//! Blocking upload backends. Call network entry points on a worker thread.
mod accounts;
mod cloud;
pub mod custom;
mod local;
mod s3;
mod services;
mod syntax;
mod transport;

pub use accounts::{accounts_ui, Accounts, S3Account};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use transport::{mime, snippet, Net, Reply, Source};

type R<T> = Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn nonempty(s: String) -> Option<String> {
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}
fn required<'a>(s: &'a str, label: &str) -> R<&'a str> {
    if s.trim().is_empty() {
        Err(format!("Configure {label} in upload settings"))
    } else {
        Ok(s)
    }
}
fn enc(s: &str) -> String {
    urlencoding::encode(s).into_owned()
}
fn remote_path(dir: &str, name: &str) -> String {
    let dir = dir.trim_matches('/');
    if dir.is_empty() {
        format!("/{name}")
    } else {
        format!("/{dir}/{name}")
    }
}
fn encode_path(s: &str) -> String {
    s.split('/').map(enc).collect::<Vec<_>>().join("/")
}
fn http_url(s: &str) -> R<reqwest::Url> {
    let u = reqwest::Url::parse(s.trim())
        .map_err(|_| format!("Expected an HTTP URL: {}", snippet(s)))?;
    if !matches!(u.scheme(), "http" | "https") || u.host().is_none() {
        return Err("Expected an HTTP or HTTPS URL".into());
    }
    Ok(u)
}
fn valid_name(s: &str) -> R<&str> {
    if s.is_empty()
        || matches!(s, "." | "..")
        || s.contains(['\\', '/'])
        || s.chars().any(char::is_control)
    {
        Err("Upload file name must be a single file name".into())
    } else {
        Ok(s)
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UploadResult {
    pub url: String,
    pub short_url: Option<String>,
    pub thumbnail_url: Option<String>,
    pub deletion_url: Option<String>,
    pub raw_response: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DestKind {
    Image,
    Text,
    File,
    UrlShortener,
    UrlSharing,
}
pub struct UploadCtx<'a> {
    pub accounts: &'a Accounts,
    pub custom: &'a [custom::CustomUploader],
    pub timeout_s: u32,
    pub proxy: &'a str,
    pub cancel: &'a AtomicBool,
    pub progress: &'a (dyn Fn(u64, u64) + Sync),
}
impl UploadCtx<'_> {
    fn check(&self) -> R<()> {
        if self.cancel.load(Ordering::Acquire) {
            Err("Cancelled".into())
        } else {
            Ok(())
        }
    }
    fn timeout(&self) -> Duration {
        Duration::from_secs(self.timeout_s.max(1).into())
    }
}
const IMAGE: &[&str] = &["Imgur", "Chevereto"];
const TEXT: &[&str] = &["Pastebin", "GitHub Gist", "Paste.ee"];
const FILE: &[&str] = &[
    "Amazon S3",
    "Google Cloud Storage",
    "Azure Blob Storage",
    "Dropbox",
    "OneDrive",
    "Google Drive",
    "Box",
    "FTP",
    "SFTP",
    "Shared folder",
    "Pushbullet",
    "Seafile",
    "Nextcloud/ownCloud",
    "Plik",
    "Streamable",
    "Send to email",
];
const SHORT: &[&str] = &["Bitly", "Polr", "YOURLS", "Kutt", "Zero width"];
const SHARE: &[&str] = &[
    "Email",
    "Twitter/X",
    "Facebook",
    "Reddit",
    "LinkedIn",
    "Pinterest",
    "Tumblr",
    "VK",
    "Google Lens",
    "Bing Visual Search",
    "Pushbullet",
];

fn presets() -> &'static [custom::CustomUploader] {
    static PRESETS: std::sync::LazyLock<Vec<custom::CustomUploader>> =
        std::sync::LazyLock::new(custom::builtin_presets);
    &PRESETS
}
pub fn destinations(kind: DestKind, custom: &[custom::CustomUploader]) -> Vec<String> {
    let group = match kind {
        DestKind::Image => IMAGE,
        DestKind::Text => TEXT,
        DestKind::File => FILE,
        DestKind::UrlShortener => SHORT,
        DestKind::UrlSharing => SHARE,
    };
    let mut list: Vec<String> = group.iter().map(|s| s.to_string()).collect();
    if matches!(kind, DestKind::Image | DestKind::Text) {
        list.extend(FILE.iter().map(|s| s.to_string()))
    }
    for u in custom.iter().chain(
        presets()
            .iter()
            .filter(|p| !custom.iter().any(|u| u.name == p.name)),
    ) {
        if !u.name.is_empty() && u.supports(kind) && !list.contains(&u.name) {
            list.push(u.name.clone())
        }
    }
    list
}
fn named<'a>(name: &str, list: &'a [custom::CustomUploader]) -> Option<&'a custom::CustomUploader> {
    list.iter().chain(presets()).find(|u| u.name == name)
}
pub fn upload_file(
    dest: &str,
    path: &Path,
    file_name: &str,
    ctx: &UploadCtx,
) -> Result<UploadResult, String> {
    ctx.check()?;
    let name = if file_name.is_empty() {
        path.file_name()
            .and_then(|v| v.to_str())
            .ok_or("Missing upload file name")?
    } else {
        file_name
    };
    let name = valid_name(name)?;
    if TEXT.contains(&dest)
        || named(dest, ctx.custom).is_some_and(|u| {
            u.supports(DestKind::Text)
                && !u.supports(DestKind::Image)
                && !u.supports(DestKind::File)
        })
    {
        let text =
            std::fs::read_to_string(path).map_err(|e| format!("Cannot read text file: {e}"))?;
        return upload_text(dest, &text, name, ctx);
    }
    dispatch(dest, Source::File(path), name, ctx)
}
pub fn upload_text(
    dest: &str,
    text: &str,
    file_name: &str,
    ctx: &UploadCtx,
) -> Result<UploadResult, String> {
    ctx.check()?;
    let mut name = valid_name(if file_name.is_empty() {
        "text.txt"
    } else {
        file_name
    })?
    .to_owned();
    if (FILE.contains(&dest) || named(dest, ctx.custom).is_some_and(|u| u.supports(DestKind::File)))
        && !name.to_ascii_lowercase().ends_with(".txt")
    {
        name.push_str(".txt")
    }
    dispatch(dest, Source::Text(text), &name, ctx)
}
fn dispatch(dest: &str, src: Source, name: &str, ctx: &UploadCtx) -> R<UploadResult> {
    ctx.check()?;
    if dest == "Send to email" {
        let link = match src {
            Source::Text(s) if http_url(s).is_ok() => UploadResult {
                url: s.trim().into(),
                ..Default::default()
            },
            _ => {
                let host = required(&ctx.accounts.email_dest, "a file host for email links")?;
                if host == dest {
                    return Err("Choose a different file host for email links".into());
                }
                dispatch(host, src, name, ctx)?
            }
        };
        ctx.check()?;
        services::email(&ctx.accounts.email_recipient, &link.url);
        return Ok(link);
    }
    if matches!(dest, "Shared folder" | "FTP" | "SFTP") {
        return local::upload(dest, src, name, ctx);
    }
    let net = Net::new(ctx)?;
    match dest {
        "Amazon S3" => s3::upload(&ctx.accounts.s3, src, name, &net),
        "Google Cloud Storage" => s3::upload(&ctx.accounts.gcs, src, name, &net),
        "Azure Blob Storage" | "Dropbox" | "Google Drive" | "OneDrive" | "Box" | "Pushbullet"
        | "Seafile" | "Nextcloud/ownCloud" | "Plik" | "Streamable" => {
            cloud::upload(dest, src, name, &net)
        }
        d if IMAGE.contains(&d) || TEXT.contains(&d) => services::upload(d, src, name, &net),
        _ => {
            let u = named(dest, ctx.custom)
                .ok_or_else(|| format!("Unknown upload destination: {dest}"))?;
            let supported = u.supports(DestKind::File)
                || match src {
                    Source::Text(_) => u.supports(DestKind::Text),
                    Source::File(_) => u.supports(DestKind::Image),
                };
            if !supported {
                return Err(format!("{dest} does not accept this upload type"));
            }
            let result = custom::run(u, src, name, &net, false)?;
            if presets().iter().any(|p| p.name == dest) && http_url(&result.url).is_err() {
                return Err(format!(
                    "{dest} did not return a URL: {}",
                    snippet(&result.raw_response)
                ));
            }
            Ok(result)
        }
    }
}
pub fn shorten_url(dest: &str, url: &str, ctx: &UploadCtx) -> Result<String, String> {
    ctx.check()?;
    http_url(url)?;
    let net = Net::new(ctx)?;
    let link = if SHORT.contains(&dest) {
        services::shorten(dest, url, &net)?
    } else {
        let u = named(dest, ctx.custom)
            .filter(|u| u.supports(DestKind::UrlShortener))
            .ok_or_else(|| format!("Unknown URL shortener: {dest}"))?;
        custom::run(u, Source::Text(url), "", &net, false)?.url
    };
    http_url(&link)?;
    Ok(link)
}
/// Use in-memory settings when sharing from a running workflow.
pub fn share_url_with_ctx(dest: &str, url: &str, ctx: &UploadCtx) -> Result<(), String> {
    ctx.check()?;
    http_url(url)?;
    if dest == "Pushbullet" {
        return cloud::push_link(url, &Net::new(ctx)?);
    }
    if SHARE.contains(&dest) {
        return services::browser_share(dest, url);
    }
    let u = named(dest, ctx.custom)
        .filter(|u| u.supports(DestKind::UrlSharing))
        .ok_or_else(|| format!("Unknown sharing destination: {dest}"))?;
    custom::run(u, Source::Text(url), "", &Net::new(ctx)?, true)?;
    Ok(())
}
pub fn share_url(dest: &str, url: &str) -> Result<(), String> {
    http_url(url)?;
    if SHARE.contains(&dest) && dest != "Pushbullet" {
        return services::browser_share(dest, url);
    }
    // The two-argument API has no context. Read the persisted account/custom settings.
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Saved {
        accounts: Accounts,
        custom_uploaders: Vec<custom::CustomUploader>,
        upload: serde_json::Value,
        general: serde_json::Value,
    }
    let saved: Saved = match std::fs::read(crate::paths::config_file()) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| format!("Cannot read upload settings: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
        Err(e) => return Err(err(e)),
    };
    let ctx = UploadCtx {
        accounts: &saved.accounts,
        custom: &saved.custom_uploaders,
        timeout_s: saved.upload["timeout_s"]
            .as_u64()
            .and_then(|n| n.try_into().ok())
            .unwrap_or(120),
        proxy: saved.general["proxy"].as_str().unwrap_or(""),
        cancel: &AtomicBool::new(false),
        progress: &|_, _| {},
    };
    share_url_with_ctx(dest, url, &ctx)
}
