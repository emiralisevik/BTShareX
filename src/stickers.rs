//! Sticker packs: catalog of optional packs, downloader (used by the installer and by
//! Settings > Stickers), and a loader that turns PNG/GIF/WebP/TGS/WebM stickers into
//! static images or timed animation frames for the editor.
//!
//! Packs are downloaded from their original public sources at install time; nothing
//! third-party is bundled inside BTShareX itself.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub enum Source {
    /// sticker-repo.github.io pack id
    StickerRepo(&'static str),
    /// GitHub directory (owner, repo, path)
    GithubDir(&'static str, &'static str, &'static str),
    /// blobs.gg guild (server) name prefix
    Blobs(&'static str),
}

#[derive(Clone, Copy, Debug)]
pub struct PackDef {
    pub id: &'static str,
    pub name: &'static str,
    pub animated: bool,
    pub approx_mb: f32,
    pub source: Source,
    pub credit: &'static str,
}

pub const PACKS: &[PackDef] = &[
    PackDef { id: "clawd-dev-life", name: "Clawd: Dev Life", animated: true, approx_mb: 3.5, source: Source::GithubDir("alwinecor", "clawd-stickers", "dev-life/gif"), credit: "alwinecor/clawd-stickers (MIT)" },
    PackDef { id: "kolobok-hd", name: "Kolobok HD", animated: true, approx_mb: 0.6, source: Source::StickerRepo("HDKolobok"), credit: "Telegram pack HDKolobok via sticker-repo" },
    PackDef { id: "peach-cat", name: "Peach Cat", animated: true, approx_mb: 1.2, source: Source::StickerRepo("cat_farsi"), credit: "Telegram pack @TgSticker via sticker-repo" },
    PackDef { id: "snoop-cigar", name: "Snoop Cigar", animated: true, approx_mb: 1.0, source: Source::StickerRepo("SnoopCigarSkins"), credit: "Telegram pack SnoopCigarSkins via sticker-repo" },
    PackDef { id: "colored-cats", name: "Colored Cats", animated: true, approx_mb: 0.7, source: Source::StickerRepo("ColoredCats"), credit: "Telegram pack ColoredCats via sticker-repo" },
    PackDef { id: "cursed-emoji", name: "Cursed Emoji", animated: true, approx_mb: 1.5, source: Source::StickerRepo("CreepyEmoji"), credit: "Telegram pack CreepyEmoji via sticker-repo" },
    PackDef { id: "game-emoji", name: "Game Emoji", animated: true, approx_mb: 1.5, source: Source::StickerRepo("GameEmoji"), credit: "Telegram pack GameEmoji via sticker-repo" },
    PackDef { id: "emoji-pack", name: "Emoji Pack", animated: true, approx_mb: 2.0, source: Source::StickerRepo("alegquin108"), credit: "Telegram pack @alegstick via sticker-repo" },
    PackDef { id: "blob-animals", name: "Blob Emoji: Animals", animated: false, approx_mb: 0.6, source: Source::Blobs("Blob Emoji 6"), credit: "blobs.gg (Apache-2.0)" },
    PackDef { id: "blob-actions", name: "Blob Emoji: Actions", animated: false, approx_mb: 0.5, source: Source::Blobs("Blob Emoji 4"), credit: "blobs.gg (Apache-2.0)" },
    PackDef { id: "blob-google", name: "Blob Emoji: Google Blobs", animated: false, approx_mb: 0.6, source: Source::Blobs("Blob Emoji 2"), credit: "blobs.gg (Apache-2.0)" },
    PackDef { id: "blob-emoticons", name: "Blob Emoji: Emoticons", animated: false, approx_mb: 0.3, source: Source::Blobs("Blob Emoji 3"), credit: "blobs.gg (Apache-2.0)" },
];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StickerEntry {
    pub file: String,
    pub emoji: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PackManifest {
    pub id: String,
    pub name: String,
    pub animated: bool,
    pub credit: String,
    pub stickers: Vec<StickerEntry>,
}

#[derive(Clone, Debug)]
pub struct InstalledPack {
    pub manifest: PackManifest,
    pub dir: PathBuf,
}

impl InstalledPack {
    pub fn files(&self) -> impl Iterator<Item = (PathBuf, &StickerEntry)> + '_ {
        self.manifest.stickers.iter().map(move |s| (self.dir.join(&s.file), s))
    }
}

/// Install-wide sticker folder (next to the exe) plus the per-user one.
pub fn sticker_roots() -> Vec<PathBuf> {
    let mut v = vec![crate::paths::exe_dir().join("Stickers"), crate::paths::data_dir().join("Stickers")];
    v.dedup();
    v
}

pub fn user_root() -> PathBuf {
    crate::paths::data_dir().join("Stickers")
}

pub fn installed_packs() -> Vec<InstalledPack> {
    let mut out: Vec<InstalledPack> = Vec::new();
    for root in sticker_roots() {
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        for e in rd.flatten() {
            let dir = e.path();
            let Ok(s) = std::fs::read_to_string(dir.join("pack.json")) else { continue };
            if let Ok(m) = serde_json::from_str::<PackManifest>(&s) {
                if !out.iter().any(|p| p.manifest.id == m.id) {
                    out.push(InstalledPack { manifest: m, dir });
                }
            }
        }
    }
    out.sort_by_key(|p| PACKS.iter().position(|d| d.id == p.manifest.id).unwrap_or(999));
    out
}

pub fn is_installed(id: &str) -> bool {
    installed_packs().iter().any(|p| p.manifest.id == id)
}

// ------------------------------------------------------------------ download

fn client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder().user_agent("BTShareX/1.0 (sticker installer)").timeout(std::time::Duration::from_secs(60)).build().map_err(|e| e.to_string())
}

fn get_bytes(c: &reqwest::blocking::Client, url: &str) -> Result<Vec<u8>, String> {
    let mut last = String::new();
    for attempt in 0..3 {
        match c.get(url).send() {
            Ok(r) if r.status().is_success() => return r.bytes().map(|b| b.to_vec()).map_err(|e| e.to_string()),
            Ok(r) => last = format!("HTTP {} for {url}", r.status()),
            Err(e) => last = e.to_string(),
        }
        std::thread::sleep(std::time::Duration::from_millis(400 * (attempt + 1)));
    }
    Err(last)
}

fn get_json(c: &reqwest::blocking::Client, url: &str) -> Result<serde_json::Value, String> {
    serde_json::from_slice(&get_bytes(c, url)?).map_err(|e| format!("{url}: {e}"))
}

/// Downloads a pack into `root/<id>`. `progress(fraction, message)`.
pub fn install_pack(def: &PackDef, root: &Path, progress: &(dyn Fn(f32, &str) + Sync), cancel: &AtomicBool) -> Result<(), String> {
    let dir = root.join(def.id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let c = client()?;
    // (url, file name, emoji, display name)
    let mut items: Vec<(String, String, String, String)> = Vec::new();
    match def.source {
        Source::StickerRepo(pack) => {
            let info = get_json(&c, &format!("https://sticker-repo.github.io/s1/info/{pack}.json"))?;
            for s in info["stickers"].as_array().cloned().unwrap_or_default() {
                let id = s["file_unique_id"].as_str().unwrap_or_default().to_string();
                let ext = s["extension"].as_str().unwrap_or("tgs").to_string();
                if id.is_empty() {
                    continue;
                }
                items.push((format!("https://sticker-repo.github.io/s1/files/{pack}/{id}.{ext}"), format!("{id}.{ext}"), s["emoji"].as_str().unwrap_or_default().to_string(), String::new()));
            }
        }
        Source::GithubDir(owner, repo, path) => {
            let list = get_json(&c, &format!("https://api.github.com/repos/{owner}/{repo}/contents/{path}"))?;
            for f in list.as_array().cloned().unwrap_or_default() {
                if f["type"] != "file" {
                    continue;
                }
                let name = f["name"].as_str().unwrap_or_default().to_string();
                let url = f["download_url"].as_str().unwrap_or_default().to_string();
                if url.is_empty() {
                    continue;
                }
                let stem = name.rsplit_once('.').map(|x| x.0).unwrap_or(&name).replace(['-', '_'], " ");
                items.push((url, name, String::new(), stem));
            }
        }
        Source::Blobs(prefix) => {
            let all = get_json(&c, "https://api.mousey.app/v3/emoji/blobs+community-blobs")?;
            let guilds = all["blobs"].as_object().cloned().unwrap_or_default();
            let g = guilds.values().find(|g| g["name"].as_str().map(|n| n.starts_with(prefix)).unwrap_or(false)).ok_or_else(|| format!("{prefix} not found on blobs.gg"))?;
            for e in g["emoji"].as_array().cloned().unwrap_or_default() {
                let id = e["id"].as_u64().map(|v| v.to_string()).or_else(|| e["id"].as_str().map(String::from)).unwrap_or_default();
                let name = e["name"].as_str().unwrap_or_default().to_string();
                let ext = if e["animated"].as_bool().unwrap_or(false) { "gif" } else { "png" };
                items.push((format!("https://cdn.discordapp.com/emojis/{id}.{ext}?size=256&quality=lossless"), format!("{name}.{ext}"), String::new(), name));
            }
        }
    }
    if items.is_empty() {
        return Err(format!("{}: no stickers found", def.name));
    }
    let total = items.len();
    let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    // small pool of parallel downloads
    let results: Vec<Result<StickerEntry, String>> = {
        use rayon::prelude::*;
        let pool = rayon::ThreadPoolBuilder::new().num_threads(6).build().map_err(|e| e.to_string())?;
        pool.install(|| {
            items
                .par_iter()
                .map(|(url, file, emoji, name)| {
                    if cancel.load(Ordering::Relaxed) {
                        return Err("Cancelled".to_string());
                    }
                    let target = dir.join(file);
                    if !target.exists() {
                        let data = get_bytes(&c, url)?;
                        std::fs::write(&target, data).map_err(|e| e.to_string())?;
                    }
                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                    progress(n as f32 / total as f32, &format!("{} ({n}/{total})", def.name));
                    Ok(StickerEntry { file: file.clone(), emoji: emoji.clone(), name: name.clone() })
                })
                .collect()
        })
    };
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }
    let mut stickers: Vec<StickerEntry> = results.into_iter().filter_map(|r| r.ok()).collect();
    if stickers.is_empty() {
        return Err(format!("{}: downloads failed", def.name));
    }
    // WebM video stickers: convert to GIF now if FFmpeg is around (otherwise on first use)
    if let Some(ff) = crate::paths::find_ffmpeg("") {
        for s in stickers.iter_mut().filter(|s| s.file.ends_with(".webm")) {
            let src = dir.join(&s.file);
            let gif = src.with_extension("gif");
            if webm_to_gif(&ff, &src, &gif).is_ok() {
                let _ = std::fs::remove_file(&src);
                s.file = gif.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            }
        }
    }
    let m = PackManifest { id: def.id.into(), name: def.name.into(), animated: def.animated, credit: def.credit.into(), stickers };
    std::fs::write(dir.join("pack.json"), serde_json::to_string_pretty(&m).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

pub fn remove_pack(id: &str) -> Result<(), String> {
    for p in installed_packs().into_iter().filter(|p| p.manifest.id == id) {
        std::fs::remove_dir_all(&p.dir).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn webm_to_gif(ff: &Path, src: &Path, dst: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let st = std::process::Command::new(ff)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-c:v", "libvpx-vp9", "-i"])
        .arg(src)
        .args(["-filter_complex", "[0:v]fps=30,scale=256:-1:flags=lanczos,split[a][b];[a]palettegen=reserve_transparent=1[p];[b][p]paletteuse=alpha_threshold=128"])
        .arg(dst)
        .creation_flags(crate::platform::CREATE_NO_WINDOW)
        .status()
        .map_err(|e| e.to_string())?;
    if st.success() {
        Ok(())
    } else {
        Err("ffmpeg failed".into())
    }
}

// ------------------------------------------------------------------ loading

/// A sticker ready for drawing: static, decoded frames, or vector (Lottie).
#[derive(Clone)]
pub enum StickerAnim {
    Static(Arc<image::RgbaImage>),
    Frames { frames: Arc<Vec<image::RgbaImage>>, delays_ms: Arc<Vec<u32>> },
    Lottie(Arc<crate::lottie::Animation>),
}

impl StickerAnim {
    pub fn is_animated(&self) -> bool {
        !matches!(self, StickerAnim::Static(_))
    }

    /// Length of one loop in milliseconds (0 for static stickers).
    pub fn duration_ms(&self) -> u32 {
        match self {
            StickerAnim::Static(_) => 0,
            StickerAnim::Frames { delays_ms, .. } => delays_ms.iter().sum::<u32>().max(1),
            StickerAnim::Lottie(a) => (a.duration_s() * 1000.0).max(1.0) as u32,
        }
    }

    /// Natural aspect ratio (w / h).
    pub fn aspect(&self) -> f32 {
        match self {
            StickerAnim::Static(i) => i.width() as f32 / i.height().max(1) as f32,
            StickerAnim::Frames { frames, .. } => frames.first().map(|f| f.width() as f32 / f.height().max(1) as f32).unwrap_or(1.0),
            StickerAnim::Lottie(a) => a.width() / a.height().max(1.0),
        }
    }

    /// Frame interval to use when exporting (ms).
    pub fn frame_interval_ms(&self) -> u32 {
        match self {
            StickerAnim::Static(_) => 100,
            StickerAnim::Frames { delays_ms, .. } => delays_ms.iter().copied().filter(|d| *d > 0).min().unwrap_or(50).clamp(20, 100),
            StickerAnim::Lottie(a) => ((1000.0 / a.fps().max(1.0)) as u32).max(33),
        }
    }

    /// Image at time `t_ms` (looping), rendered/scaled to w×h.
    pub fn frame_at(&self, t_ms: u32, w: u32, h: u32) -> image::RgbaImage {
        let w = w.max(1);
        let h = h.max(1);
        let scale = |img: &image::RgbaImage| {
            if img.width() == w && img.height() == h {
                img.clone()
            } else {
                image::imageops::resize(img, w, h, image::imageops::FilterType::Triangle)
            }
        };
        match self {
            StickerAnim::Static(i) => scale(i),
            StickerAnim::Frames { frames, delays_ms } => {
                let total = delays_ms.iter().sum::<u32>().max(1);
                let mut t = t_ms % total;
                for (f, d) in frames.iter().zip(delays_ms.iter()) {
                    if t < *d {
                        return scale(f);
                    }
                    t -= d;
                }
                frames.last().map(scale).unwrap_or_else(|| image::RgbaImage::new(w, h))
            }
            StickerAnim::Lottie(a) => {
                let dur = (a.duration_s() * 1000.0).max(1.0);
                let frame = ((t_ms as f32 % dur) / 1000.0) * a.fps();
                a.render(frame, w, h)
            }
        }
    }
}

pub fn load_gif_frames(data: &[u8]) -> Result<StickerAnim, String> {
    use image::AnimationDecoder;
    let dec = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(data)).map_err(|e| e.to_string())?;
    let mut frames = Vec::new();
    let mut delays = Vec::new();
    for f in dec.into_frames() {
        let f = f.map_err(|e| e.to_string())?;
        let (n, d) = f.delay().numer_denom_ms();
        let ms = if d == 0 { 100 } else { n / d };
        delays.push(if ms < 20 { 100 } else { ms });
        frames.push(f.into_buffer());
        if frames.len() > 600 {
            break;
        }
    }
    match frames.len() {
        0 => Err("empty GIF".into()),
        1 => Ok(StickerAnim::Static(Arc::new(frames.remove(0)))),
        _ => Ok(StickerAnim::Frames { frames: Arc::new(frames), delays_ms: Arc::new(delays) }),
    }
}

pub fn load_sticker(path: &Path) -> Result<StickerAnim, String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "tgs" | "json" => Ok(StickerAnim::Lottie(Arc::new(crate::lottie::Animation::load(path)?))),
        "gif" => load_gif_frames(&std::fs::read(path).map_err(|e| e.to_string())?),
        "webm" => {
            let ff = crate::paths::find_ffmpeg("").ok_or("This video sticker needs FFmpeg (Settings > Recording > Download FFmpeg).")?;
            let gif = path.with_extension("gif");
            if !gif.exists() {
                webm_to_gif(&ff, path, &gif)?;
            }
            load_gif_frames(&std::fs::read(&gif).map_err(|e| e.to_string())?)
        }
        _ => crate::codec::load_image(path).map(|i| StickerAnim::Static(Arc::new(i))),
    }
}

// ------------------------------------------------------------------ donation page sticker

const SAD: &[&str] = &["😢", "😭", "😔", "😞", "🆘", "😨", "🥺", "😥", "😓", "😩", "😫", "☹️", "🙁", "😿"];

static FALLBACK_SAD: &[(&str, &[u8])] = &[
    ("ablobsad.gif", include_bytes!("../assets/donate/ablobsad.gif")),
    ("ablobcry.gif", include_bytes!("../assets/donate/ablobcry.gif")),
    ("ablobwavesob.gif", include_bytes!("../assets/donate/ablobwavesob.gif")),
    ("blobpleading.png", include_bytes!("../assets/donate/blobpleading.png")),
    ("blobsadpats.png", include_bytes!("../assets/donate/blobsadpats.png")),
];

/// A random sad sticker for the donation page: a sad Kolobok when that pack is installed,
/// otherwise one of the built-in sad blobs. `avoid` = index shown last time.
pub fn random_sad_sticker(avoid: Option<String>) -> (String, Option<StickerAnim>) {
    use rand::seq::SliceRandom;
    let mut rng = rand::thread_rng();
    {
        // every sad sticker from every installed pack
        let mut sad: Vec<PathBuf> = installed_packs().iter().flat_map(|k| k.files().filter(|(_, s)| SAD.iter().any(|e| s.emoji.contains(e))).map(|(p, _)| p).collect::<Vec<_>>()).collect();
        if sad.len() > 1 {
            sad.retain(|p| Some(p.display().to_string()) != avoid);
        }
        if let Some(p) = sad.choose(&mut rng) {
            if let Ok(s) = load_sticker(p) {
                return (p.display().to_string(), Some(s));
            }
        }
    }
    let choices: Vec<&(&str, &[u8])> = FALLBACK_SAD.iter().filter(|(n, _)| Some(n.to_string()) != avoid).collect();
    if let Some((name, data)) = choices.choose(&mut rng) {
        let anim = if name.ends_with(".gif") { load_gif_frames(data).ok() } else { image::load_from_memory(data).ok().map(|i| StickerAnim::Static(Arc::new(i.to_rgba8()))) };
        return (name.to_string(), anim);
    }
    (String::new(), None)
}

fn sad_len_one(_p: &InstalledPack) -> bool {
    false
}

// ------------------------------------------------------------------ previews (installer)

/// A downloaded preview sticker: (emoji tag, file extension, raw bytes).
pub type Preview = (String, String, Vec<u8>);

/// Downloads `n` small sample stickers of a pack for the installer's picker.
/// Picks stickers with different emoji tags so the preview shows the pack's range.
pub fn fetch_previews(def: &PackDef, n: usize) -> Result<Vec<Preview>, String> {
    let c = client()?;
    let mut picks: Vec<(String, String, String)> = Vec::new(); // (url, ext, emoji)
    match def.source {
        Source::StickerRepo(pack) => {
            let info = get_json(&c, &format!("https://sticker-repo.github.io/s1/info/{pack}.json"))?;
            let list = info["stickers"].as_array().cloned().unwrap_or_default();
            // prefer different emoji tags, then fill up with the rest
            let mut seen: Vec<String> = Vec::new();
            let mut order: Vec<&serde_json::Value> = Vec::new();
            for s in list.iter() {
                let e = s["emoji"].as_str().unwrap_or_default().to_string();
                if !seen.contains(&e) {
                    seen.push(e);
                    order.push(s);
                }
            }
            for s in list.iter() {
                if !order.iter().any(|o| std::ptr::eq(*o, s)) {
                    order.push(s);
                }
            }
            for s in order {
                let emoji = s["emoji"].as_str().unwrap_or_default().to_string();
                let id = s["file_unique_id"].as_str().unwrap_or_default();
                let ext = s["extension"].as_str().unwrap_or("tgs").to_string();
                picks.push((format!("https://sticker-repo.github.io/s1/files/{pack}/{id}.{ext}"), ext, emoji));
                if picks.len() >= n {
                    break;
                }
            }
        }
        Source::GithubDir(owner, repo, path) => {
            let list = get_json(&c, &format!("https://api.github.com/repos/{owner}/{repo}/contents/{path}"))?;
            for f in list.as_array().cloned().unwrap_or_default().iter().filter(|f| f["type"] == "file").step_by(7).take(n) {
                let name = f["name"].as_str().unwrap_or_default();
                let ext = name.rsplit('.').next().unwrap_or("gif").to_string();
                picks.push((f["download_url"].as_str().unwrap_or_default().to_string(), ext, String::new()));
            }
        }
        Source::Blobs(prefix) => {
            let all = get_json(&c, "https://api.mousey.app/v3/emoji/blobs+community-blobs")?;
            let guilds = all["blobs"].as_object().cloned().unwrap_or_default();
            let g = guilds.values().find(|g| g["name"].as_str().map(|x| x.starts_with(prefix)).unwrap_or(false)).ok_or("pack not found")?;
            let emoji = g["emoji"].as_array().cloned().unwrap_or_default();
            // prefer animated ones for a livelier preview
            let mut list: Vec<&serde_json::Value> = emoji.iter().filter(|e| e["animated"].as_bool().unwrap_or(false)).collect();
            list.extend(emoji.iter().filter(|e| !e["animated"].as_bool().unwrap_or(false)));
            for e in list.into_iter().take(n) {
                let id = e["id"].as_u64().map(|v| v.to_string()).unwrap_or_default();
                let ext = if e["animated"].as_bool().unwrap_or(false) { "gif" } else { "png" };
                picks.push((format!("https://cdn.discordapp.com/emojis/{id}.{ext}?size=96&quality=lossless"), ext.to_string(), String::new()));
            }
        }
    }
    let mut out = Vec::new();
    for (url, ext, emoji) in picks {
        if let Ok(data) = get_bytes(&c, &url) {
            out.push((emoji, ext, data));
        }
    }
    Ok(out)
}

/// Decodes sticker bytes (tgs / gif / png / webp; webm is not previewable without FFmpeg).
pub fn load_sticker_bytes(data: &[u8], ext: &str) -> Result<StickerAnim, String> {
    match ext {
        "tgs" => Ok(StickerAnim::Lottie(Arc::new(crate::lottie::Animation::from_tgs(data)?))),
        "json" => Ok(StickerAnim::Lottie(Arc::new(crate::lottie::Animation::from_json(data)?))),
        "gif" => load_gif_frames(data),
        "webm" => Err("video sticker".into()),
        _ => image::load_from_memory(data).map(|i| StickerAnim::Static(Arc::new(i.to_rgba8()))).map_err(|e| e.to_string()),
    }
}

/// Downloads one crying Kolobok HD sticker (for the uninstall prompt). Falls back to an embedded sad blob.
pub fn crying_kolobok() -> Option<StickerAnim> {
    let got = (|| -> Result<StickerAnim, String> {
        let c = client()?;
        let info = get_json(&c, "https://sticker-repo.github.io/s1/info/HDKolobok.json")?;
        let list = info["stickers"].as_array().cloned().unwrap_or_default();
        let pick = list
            .iter()
            .find(|s| s["emoji"].as_str().map(|e| e.contains("\u{1F62D}")).unwrap_or(false))
            .or_else(|| list.iter().find(|s| s["emoji"].as_str().map(|e| SAD.iter().any(|x| e.contains(x))).unwrap_or(false)))
            .ok_or("none")?;
        let id = pick["file_unique_id"].as_str().unwrap_or_default();
        let ext = pick["extension"].as_str().unwrap_or("tgs");
        let data = get_bytes(&c, &format!("https://sticker-repo.github.io/s1/files/HDKolobok/{id}.{ext}"))?;
        load_sticker_bytes(&data, ext)
    })();
    got.ok().or_else(|| random_sad_sticker(None).1)
}
