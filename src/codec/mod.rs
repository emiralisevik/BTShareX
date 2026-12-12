//! BTShareX's own codecs:
//! * `bti`  - lossless still image format (context-modelled range coding)
//! * `btv`  - lossless screen video format (tile skipping + residual rANS)
//! * `pack` - fast general purpose residual compressor used by `btv`
//! * `gifenc` - frame differencing animated GIF encoder

pub mod bti;
pub mod btv;
pub mod gifenc;
pub mod pack;
pub mod rc;

use image::RgbaImage;
use std::path::Path;

/// Loads any supported image, including BTI.
pub fn load_image(path: &Path) -> Result<RgbaImage, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    load_image_bytes(&data)
}

pub fn load_image_bytes(data: &[u8]) -> Result<RgbaImage, String> {
    if bti::is_bti(data) {
        return bti::decode(data);
    }
    image::load_from_memory(data).map(|i| i.to_rgba8()).map_err(|e| e.to_string())
}

pub fn is_image_ext(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "bmp" | "tif" | "tiff" | "webp" | "ico" | "bti")
}

pub fn is_video_ext(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "mp4" | "webm" | "mkv" | "avi" | "mov" | "btv" | "flv" | "wmv" | "m4v")
}

pub fn is_text_ext(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "txt" | "log" | "md" | "json" | "xml" | "csv" | "ini" | "cfg" | "yml" | "yaml" | "toml" | "rs" | "cs" | "js" | "ts" | "py" | "html" | "css" | "c" | "cpp" | "h" | "java" | "go" | "sh" | "bat" | "ps1" | "sql")
}
