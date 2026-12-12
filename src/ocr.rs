//! Offline OCR using the Windows built-in engine (Windows.Media.Ocr). No downloads,
//! no cloud, works on any Windows 10/11 PC with the language's OCR pack installed.

use image::RgbaImage;
use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

fn init_com() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
}

/// Available OCR languages as (BCP-47 tag, display name).
pub fn languages() -> Vec<(String, String)> {
    init_com();
    let mut v = Vec::new();
    if let Ok(list) = OcrEngine::AvailableRecognizerLanguages() {
        for l in list {
            v.push((l.LanguageTag().map(|s| s.to_string()).unwrap_or_default(), l.DisplayName().map(|s| s.to_string()).unwrap_or_default()));
        }
    }
    v
}

/// Recognises text. `lang` = BCP-47 tag or empty for the user's profile languages.
pub fn recognize(img: &RgbaImage, lang: &str, single_line: bool) -> Result<String, String> {
    init_com();
    let max = OcrEngine::MaxImageDimension().unwrap_or(10000).max(100);
    // tiny text recognises far better when upscaled; huge images must be downscaled
    let mut work = img.clone();
    let (w, h) = (work.width(), work.height());
    if h < 60 || w < 60 {
        work = image::imageops::resize(&work, w * 3, h * 3, image::imageops::FilterType::CatmullRom);
    } else if h < 200 {
        work = image::imageops::resize(&work, w * 2, h * 2, image::imageops::FilterType::CatmullRom);
    }
    if work.width() > max || work.height() > max {
        let s = max as f32 / work.width().max(work.height()) as f32;
        work = image::imageops::resize(&work, (work.width() as f32 * s) as u32, (work.height() as f32 * s) as u32, image::imageops::FilterType::Triangle);
    }
    let mut bgra = work.as_raw().clone();
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
        p[3] = 255;
    }
    let run = || -> windows::core::Result<String> {
        let writer = DataWriter::new()?;
        writer.WriteBytes(&bgra)?;
        let buffer = writer.DetachBuffer()?;
        let bmp = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(&buffer, BitmapPixelFormat::Bgra8, work.width() as i32, work.height() as i32, BitmapAlphaMode::Premultiplied)?;
        let engine = if lang.trim().is_empty() {
            OcrEngine::TryCreateFromUserProfileLanguages()?
        } else {
            OcrEngine::TryCreateFromLanguage(&Language::CreateLanguage(&HSTRING::from(lang))?)?
        };
        let result = engine.RecognizeAsync(&bmp)?.get()?;
        let mut lines = Vec::new();
        for line in result.Lines()? {
            lines.push(line.Text()?.to_string());
        }
        Ok(if single_line { lines.join(" ") } else { lines.join("\n") })
    };
    run().map_err(|e| format!("OCR failed: {e}. Install the OCR language in Windows Settings > Time & language > Language."))
}
