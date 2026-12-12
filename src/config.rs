//! All persistent settings. Stored as human-readable JSON in the settings folder
//! (portable mode: next to the executable if a `portable` file exists).
//! Every struct uses `#[serde(default)]` so old/partial config files always load.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

macro_rules! enum_all {
    ($name:ident { $($v:ident => $label:expr),* $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
        pub enum $name { $($v),* }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$v),*];
            pub fn label(self) -> &'static str { match self { $($name::$v => $label),* } }
        }
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.label()) }
        }
    };
}

enum_all!(Action {
    None => "None",
    // Upload
    FileUpload => "Upload file",
    FolderUpload => "Upload folder",
    ClipboardUpload => "Upload from clipboard",
    ClipboardUploadWithContentViewer => "Upload from clipboard with content viewer",
    UploadText => "Upload text",
    UploadURL => "Upload from URL",
    DragDropUpload => "Drag and drop upload",
    ShortenURL => "Shorten URL",
    StopUploads => "Stop all active uploads",
    // Screen capture
    PrintScreen => "Capture entire screen",
    ActiveWindow => "Capture active window",
    CustomWindow => "Capture pre-configured window",
    ActiveMonitor => "Capture active monitor",
    RectangleRegion => "Capture region",
    RectangleLight => "Capture region (Light)",
    RectangleTransparent => "Capture region (Transparent)",
    CustomRegion => "Capture pre-configured region",
    LastRegion => "Capture last region",
    ScrollingCapture => "Scrolling capture",
    AutoCapture => "Auto capture",
    StartAutoCapture => "Start/Stop auto capture using last region",
    StopAutoCapture => "Stop auto capture",
    TextCapture => "Text capture (OCR region to clipboard)",
    DelayedRegion => "Capture region after delay",
    // Screen record
    ScreenRecorder => "Screen recording",
    ScreenRecorderActiveWindow => "Screen recording (Active window)",
    ScreenRecorderCustomRegion => "Screen recording (Pre-configured region)",
    StartScreenRecorder => "Start/Stop screen recording using last region",
    ScreenRecorderGIF => "Screen recording (GIF)",
    ScreenRecorderGIFActiveWindow => "Screen recording (GIF, Active window)",
    ScreenRecorderGIFCustomRegion => "Screen recording (GIF, Pre-configured region)",
    StartScreenRecorderGIF => "Start/Stop screen recording (GIF) using last region",
    ScreenRecorderLossless => "Screen recording (BTV lossless)",
    InstantReplaySave => "Save instant replay (last N seconds)",
    StopScreenRecording => "Stop screen recording",
    PauseScreenRecording => "Pause/Resume screen recording",
    AbortScreenRecording => "Abort screen recording",
    // Tools
    ColorPicker => "Color picker",
    ScreenColorPicker => "Screen color picker",
    Ruler => "Ruler",
    PinToScreen => "Pin to screen",
    PinToScreenFromScreen => "Pin to screen (From screen)",
    PinToScreenFromClipboard => "Pin to screen (From clipboard)",
    PinToScreenFromFile => "Pin to screen (From file)",
    PinToScreenCloseAll => "Pin to screen (Close all)",
    ImageEditor => "Image editor",
    ImageBeautifier => "Image beautifier",
    ImageEffects => "Image effects",
    ImageViewer => "Image viewer",
    ImageCombiner => "Image combiner",
    ImageSplitter => "Image splitter",
    ImageThumbnailer => "Image thumbnailer",
    ImageConverter => "Image converter / optimizer",
    VideoConverter => "Video converter",
    VideoThumbnailer => "Video thumbnailer",
    VideoPlayer => "BTV video player / exporter",
    AnalyzeImage => "Analyze image (AI)",
    OCR => "OCR",
    QRCode => "QR code",
    QRCodeDecodeFromScreen => "QR code (Scan screen)",
    QRCodeScanRegion => "QR code (Scan region)",
    HashCheck => "Hash checker",
    Metadata => "Metadata viewer",
    StripMetadata => "Strip metadata",
    IndexFolder => "Directory indexer",
    ClipboardViewer => "Clipboard viewer",
    BorderlessWindow => "Borderless window",
    ActiveWindowBorderless => "Make active window borderless",
    ActiveWindowTopMost => "Make active window top most",
    InspectWindow => "Inspect window",
    MonitorTest => "Monitor test",
    ScreenTearingTest => "Screen tearing test",
    // Other
    DisableHotkeys => "Disable/Enable hotkeys",
    OpenMainWindow => "Open main window",
    OpenScreenshotsFolder => "Open screenshots folder",
    OpenHistory => "Open history window",
    OpenImageHistory => "Open image history window",
    ToggleActionsToolbar => "Toggle actions toolbar",
    ToggleTrayMenu => "Toggle tray menu",
    OpenSettings => "Open settings",
    ExitShareX => "Exit BTShareX",
});

impl Action {
    pub fn category(self) -> &'static str {
        use Action::*;
        match self {
            None => "",
            FileUpload | FolderUpload | ClipboardUpload | ClipboardUploadWithContentViewer | UploadText | UploadURL | DragDropUpload | ShortenURL | StopUploads => "Upload",
            PrintScreen | ActiveWindow | CustomWindow | ActiveMonitor | RectangleRegion | RectangleLight | RectangleTransparent | CustomRegion | LastRegion | ScrollingCapture | AutoCapture | StartAutoCapture | StopAutoCapture | TextCapture | DelayedRegion => "Screen capture",
            ScreenRecorder | ScreenRecorderActiveWindow | ScreenRecorderCustomRegion | StartScreenRecorder | ScreenRecorderGIF | ScreenRecorderGIFActiveWindow | ScreenRecorderGIFCustomRegion | StartScreenRecorderGIF | ScreenRecorderLossless | InstantReplaySave | StopScreenRecording | PauseScreenRecording | AbortScreenRecording => "Screen record",
            DisableHotkeys | OpenMainWindow | OpenScreenshotsFolder | OpenHistory | OpenImageHistory | ToggleActionsToolbar | ToggleTrayMenu | OpenSettings | ExitShareX => "Other",
            _ => "Tools",
        }
    }
    pub fn icon(self) -> &'static str {
        use Action::*;
        match self.category() {
            "Upload" => "⬆",
            "Screen capture" => match self {
                PrintScreen => "🖵",
                ActiveWindow | CustomWindow => "🗔",
                ScrollingCapture => "⇕",
                TextCapture => "🔤",
                _ => "⛶",
            },
            "Screen record" => "⏺",
            "Tools" => match self {
                ColorPicker | ScreenColorPicker => "🎨",
                Ruler => "📏",
                OCR => "🔤",
                QRCode | QRCodeDecodeFromScreen | QRCodeScanRegion => "▦",
                PinToScreen | PinToScreenFromScreen | PinToScreenFromClipboard | PinToScreenFromFile | PinToScreenCloseAll => "📌",
                ImageEditor => "✏",
                _ => "🔧",
            },
            _ => "⚙",
        }
    }
}

enum_all!(AfterCaptureTask {
    ShowQuickTaskMenu => "Show quick task menu",
    ShowAfterCaptureWindow => "Show \"After capture\" window",
    BeautifyImage => "Beautify image",
    AddImageEffects => "Add image effects",
    AnnotateImage => "Open in image editor",
    CopyImageToClipboard => "Copy image to clipboard",
    PinToScreen => "Pin to screen",
    SendImageToPrinter => "Print image",
    SaveImageToFile => "Save image to file",
    SaveImageToFileWithDialog => "Save image to file as...",
    SaveThumbnailImageToFile => "Save thumbnail image to file",
    PerformActions => "Perform actions",
    CopyFileToClipboard => "Copy file to clipboard",
    CopyFilePathToClipboard => "Copy file path to clipboard",
    CopyFolderPathToClipboard => "Copy folder path to clipboard",
    ShowInExplorer => "Show file in explorer",
    AnalyzeImage => "Analyze image (AI)",
    ScanQRCode => "Recognize QR code",
    DoOCR => "Recognize text (OCR)",
    ShowBeforeUploadWindow => "Show \"Before upload\" window",
    UploadImageToHost => "Upload image to host",
    DeleteFile => "Delete file locally",
});

enum_all!(AfterUploadTask {
    ShowAfterUploadWindow => "Show \"After upload\" window",
    UseURLShortener => "Shorten URL",
    ShareURL => "Share URL",
    CopyURLToClipboard => "Copy URL to clipboard",
    OpenURL => "Open URL",
    ShowQRCode => "Show QR code window",
});

enum_all!(ImageFormat {
    Png => "PNG",
    Jpeg => "JPEG",
    Gif => "GIF",
    Bmp => "BMP",
    Tiff => "TIFF",
    WebP => "WebP (lossless)",
    Bti => "BTI (BTShareX lossless)",
});

impl ImageFormat {
    pub fn ext(self) -> &'static str {
        match self {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Gif => "gif",
            ImageFormat::Bmp => "bmp",
            ImageFormat::Tiff => "tif",
            ImageFormat::WebP => "webp",
            ImageFormat::Bti => "bti",
        }
    }
}

enum_all!(RecordOutput {
    Mp4 => "MP4",
    Gif => "GIF",
    FfmpegMp4 => "MP4 via FFmpeg (choose codec)",
    WebM => "WebM via FFmpeg",
    Mkv => "MKV via FFmpeg",
    Btv => "Lossless BTV (opens only in BTShareX)",
});

enum_all!(VideoCodec {
    X264 => "H.264 / x264 (CPU)",
    X265 => "H.265 / x265 (CPU)",
    Vp8 => "VP8 (CPU)",
    Vp9 => "VP9 (CPU)",
    Av1 => "AV1 / SVT-AV1 (CPU)",
    H264Nvenc => "H.264 / NVENC (NVIDIA)",
    HevcNvenc => "HEVC / NVENC (NVIDIA)",
    Av1Nvenc => "AV1 / NVENC (NVIDIA)",
    H264Amf => "H.264 / AMF (AMD)",
    HevcAmf => "HEVC / AMF (AMD)",
    H264Qsv => "H.264 / Quick Sync (Intel)",
    HevcQsv => "HEVC / Quick Sync (Intel)",
    X264Lossless => "H.264 lossless (x264 qp 0)",
    Ffv1 => "FFV1 lossless (MKV)",
});

impl VideoCodec {
    pub fn ffmpeg_name(self) -> &'static str {
        use VideoCodec::*;
        match self {
            X264 | X264Lossless => "libx264",
            X265 => "libx265",
            Vp8 => "libvpx",
            Vp9 => "libvpx-vp9",
            Av1 => "libsvtav1",
            H264Nvenc => "h264_nvenc",
            HevcNvenc => "hevc_nvenc",
            Av1Nvenc => "av1_nvenc",
            H264Amf => "h264_amf",
            HevcAmf => "hevc_amf",
            H264Qsv => "h264_qsv",
            HevcQsv => "hevc_qsv",
            Ffv1 => "ffv1",
        }
    }
    pub fn is_hardware(self) -> bool {
        self.ffmpeg_name().contains('_')
    }
}

enum_all!(CaptureSource {
    Auto => "Auto (DXGI if possible, else GDI)",
    Dxgi => "DXGI Desktop Duplication (GPU, fast)",
    Gdi => "GDI BitBlt (compatible)",
    FfmpegDdagrab => "FFmpeg ddagrab (GPU zero-copy)",
    FfmpegGdigrab => "FFmpeg gdigrab",
});

enum_all!(Theme {
    Dark => "Dark",
    Light => "Light",
    System => "Match Windows",
});

enum_all!(Renderer {
    Wgpu => "Vulkan (recommended)",
    Glow => "OpenGL (older PCs)",
});

enum_all!(ToastClickAction {
    CloseNotification => "Close notification",
    AnnotateImage => "Edit image",
    CopyImageToClipboard => "Copy image",
    CopyFile => "Copy file",
    CopyFilePath => "Copy file path",
    CopyUrl => "Copy URL",
    OpenFile => "Open file",
    OpenFolder => "Open folder",
    OpenUrl => "Open URL",
    Upload => "Upload file",
    PinToScreen => "Pin to screen",
    DeleteFile => "Delete file",
});

enum_all!(FileExistAction {
    Ask => "Ask what to do",
    Overwrite => "Overwrite file",
    UniqueName => "Append number to file name",
    Cancel => "Do not save",
});

enum_all!(TrayClickAction {
    RectangleRegion => "Capture region",
    PrintScreen => "Capture entire screen",
    OpenMainWindow => "Open main window",
    ScreenRecorder => "Screen recording",
    ClipboardUpload => "Upload clipboard",
    OpenScreenshotsFolder => "Open screenshots folder",
    Nothing => "Do nothing",
});

enum_all!(EditorTool {
    Select => "Select / move",
    Rectangle => "Rectangle",
    Ellipse => "Ellipse",
    Freehand => "Freehand",
    FreehandArrow => "Freehand arrow",
    Line => "Line",
    Arrow => "Arrow",
    Text => "Text",
    TextOutline => "Text (outline)",
    TextBackground => "Text (background)",
    SpeechBalloon => "Speech balloon",
    Step => "Step number",
    Magnify => "Magnify",
    Image => "Insert image",
    Sticker => "Emoji sticker",
    Cursor => "Cursor",
    SmartEraser => "Smart eraser",
    Blur => "Blur",
    Pixelate => "Pixelate",
    Highlight => "Highlight",
    Spotlight => "Spotlight",
    Crop => "Crop",
    CutOut => "Cut out",
});

// ---------------------------------------------------------------- hotkeys

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    /// Win32 virtual-key code
    pub vk: u32,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

impl Hotkey {
    pub const fn new(vk: u32, ctrl: bool, alt: bool, shift: bool) -> Self {
        Hotkey { vk, ctrl, alt, shift, win: false }
    }
    pub fn is_set(&self) -> bool {
        self.vk != 0
    }
}

impl std::fmt::Display for Hotkey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if !self.is_set() {
            return f.write_str("None");
        }
        let mut s = String::new();
        if self.ctrl {
            s.push_str("Ctrl + ");
        }
        if self.alt {
            s.push_str("Alt + ");
        }
        if self.shift {
            s.push_str("Shift + ");
        }
        if self.win {
            s.push_str("Win + ");
        }
        s.push_str(&crate::platform::vk_name(self.vk));
        f.write_str(&s)
    }
}

/// Per-workflow overrides of the global task settings (ShareX "task settings" per hotkey).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskOverride {
    pub enabled: bool,
    pub after_capture: Vec<AfterCaptureTask>,
    pub after_upload: Vec<AfterUploadTask>,
    pub image_destination: Option<String>,
    pub file_destination: Option<String>,
    pub screenshots_folder: Option<String>,
    pub name_pattern: Option<String>,
    pub image_effect_preset: Option<String>,
    pub capture_delay: Option<f32>,
    pub show_cursor: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Workflow {
    pub id: u64,
    pub action: Action,
    pub hotkey: Hotkey,
    pub description: String,
    pub enabled: bool,
    pub overrides: TaskOverride,
}

impl Default for Workflow {
    fn default() -> Self {
        Workflow { id: rand::random(), action: Action::None, hotkey: Hotkey::default(), description: String::new(), enabled: true, overrides: TaskOverride::default() }
    }
}

impl Workflow {
    fn new(action: Action, hk: Hotkey) -> Self {
        Workflow { action, hotkey: hk, ..Default::default() }
    }
    pub fn title(&self) -> String {
        if self.description.trim().is_empty() {
            self.action.label().to_string()
        } else {
            self.description.clone()
        }
    }
}

// VK codes
pub const VK_SNAPSHOT: u32 = 0x2C;

fn default_workflows() -> Vec<Workflow> {
    vec![
        Workflow::new(Action::RectangleRegion, Hotkey::new(VK_SNAPSHOT, true, false, false)),
        Workflow::new(Action::PrintScreen, Hotkey::new(VK_SNAPSHOT, false, false, false)),
        Workflow::new(Action::ActiveWindow, Hotkey::new(VK_SNAPSHOT, false, true, false)),
        Workflow::new(Action::ScreenRecorder, Hotkey::new(VK_SNAPSHOT, false, false, true)),
        Workflow::new(Action::ScreenRecorderGIF, Hotkey::new(VK_SNAPSHOT, true, false, true)),
        Workflow::new(Action::TextCapture, Hotkey::new(0x54, true, false, true)), // Ctrl+Shift+T
        Workflow::new(Action::PinToScreenFromScreen, Hotkey::new(0x50, true, false, true)), // Ctrl+Shift+P
        Workflow::new(Action::ScreenColorPicker, Hotkey::new(0x43, true, false, true)), // Ctrl+Shift+C
    ]
}

// ---------------------------------------------------------------- settings groups

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralSettings {
    pub run_at_startup: bool,
    pub start_minimized: bool,
    pub minimize_to_tray: bool,
    pub close_to_tray: bool,
    pub show_tray: bool,
    pub tray_left_click: TrayClickAction,
    pub tray_double_click: TrayClickAction,
    pub tray_middle_click: TrayClickAction,
    pub play_sounds: bool,
    pub show_toast: bool,
    pub toast_duration_s: f32,
    pub toast_click: ToastClickAction,
    pub toast_right_click: ToastClickAction,
    pub toast_middle_click: ToastClickAction,
    pub disable_toast_in_fullscreen: bool,
    pub screenshots_folder: String,
    pub use_subfolder_pattern: bool,
    pub subfolder_pattern: String,
    pub hotkeys_disabled: bool,
    pub check_clipboard_for_url_on_start: bool,
    pub auto_cleanup_days: u32,
    pub max_parallel_uploads: u32,
    pub low_resource_mode: bool,
    pub ffmpeg_path: String,
    pub proxy: String,
    pub first_run_done: bool,
    /// download new releases from GitHub automatically
    pub auto_update: bool,
    pub show_actions_toolbar: bool,
    pub actions_toolbar_items: Vec<Action>,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        GeneralSettings {
            run_at_startup: false,
            start_minimized: false,
            minimize_to_tray: true,
            close_to_tray: true,
            show_tray: true,
            tray_left_click: TrayClickAction::RectangleRegion,
            tray_double_click: TrayClickAction::OpenMainWindow,
            tray_middle_click: TrayClickAction::ClipboardUpload,
            play_sounds: true,
            show_toast: true,
            toast_duration_s: 3.0,
            toast_click: ToastClickAction::OpenUrl,
            toast_right_click: ToastClickAction::CloseNotification,
            toast_middle_click: ToastClickAction::AnnotateImage,
            disable_toast_in_fullscreen: true,
            screenshots_folder: String::new(),
            use_subfolder_pattern: true,
            subfolder_pattern: "%y-%mo".into(),
            hotkeys_disabled: false,
            check_clipboard_for_url_on_start: false,
            auto_cleanup_days: 0,
            max_parallel_uploads: 3,
            low_resource_mode: false,
            ffmpeg_path: String::new(),
            proxy: String::new(),
            first_run_done: false,
            auto_update: true,
            show_actions_toolbar: false,
            actions_toolbar_items: vec![Action::RectangleRegion, Action::PrintScreen, Action::ScreenRecorder, Action::ScreenRecorderGIF, Action::ScreenColorPicker, Action::OCR, Action::ClipboardUpload],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureSettings {
    pub show_cursor: bool,
    pub delay_s: f32,
    pub capture_transparent_windows: bool,
    pub window_shadow: bool,
    pub window_client_area_only: bool,
    pub auto_hide_taskbar: bool,
    pub capture_hidden_window_content: bool,
    pub custom_region: [i32; 4],
    pub custom_window_title: String,
    pub auto_capture_interval_s: f32,
    pub auto_capture_repeat_limit: u32,
    pub auto_capture_minimize: bool,
    pub auto_capture_fullscreen: bool,
    pub scrolling_scroll_delay_ms: u32,
    pub scrolling_max_scrolls: u32,
    pub scrolling_scroll_amount: i32,
    pub scrolling_start_delay_ms: u32,
    pub scrolling_auto_upload: bool,
    pub ocr_language: String,
    pub ocr_auto_copy: bool,
    pub ocr_single_line: bool,
    pub screen_tearing_test_speed: f32,
}

impl Default for CaptureSettings {
    fn default() -> Self {
        CaptureSettings {
            show_cursor: false,
            delay_s: 0.0,
            capture_transparent_windows: false,
            window_shadow: false,
            window_client_area_only: false,
            auto_hide_taskbar: false,
            capture_hidden_window_content: true,
            custom_region: [0, 0, 800, 600],
            custom_window_title: String::new(),
            auto_capture_interval_s: 60.0,
            auto_capture_repeat_limit: 0,
            auto_capture_minimize: false,
            auto_capture_fullscreen: false,
            scrolling_scroll_delay_ms: 300,
            scrolling_max_scrolls: 30,
            scrolling_scroll_amount: 2,
            scrolling_start_delay_ms: 300,
            scrolling_auto_upload: false,
            ocr_language: String::new(),
            ocr_auto_copy: true,
            ocr_single_line: false,
            screen_tearing_test_speed: 600.0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct RegionSettings {
    pub dim_opacity: f32,
    pub show_magnifier: bool,
    pub magnifier_pixels: u32,
    pub magnifier_zoom: u32,
    pub show_crosshair: bool,
    pub show_info: bool,
    pub show_fps: bool,
    pub snap_to_windows: bool,
    pub snap_to_controls: bool,
    pub instant_on_click: bool,
    pub multi_region: bool,
    pub confirm_with_double_click: bool,
    pub quick_crop: bool,
    pub annotate_in_overlay: bool,
    pub snap_sizes: Vec<[u32; 2]>,
    pub border_color: [u8; 4],
    pub fixed_size: Option<[u32; 2]>,
    pub color_picker_format: String,
}

impl Default for RegionSettings {
    fn default() -> Self {
        RegionSettings {
            dim_opacity: 0.45,
            show_magnifier: true,
            magnifier_pixels: 15,
            magnifier_zoom: 10,
            show_crosshair: false,
            show_info: true,
            show_fps: false,
            snap_to_windows: true,
            snap_to_controls: false,
            instant_on_click: false,
            multi_region: false,
            confirm_with_double_click: false,
            quick_crop: true,
            annotate_in_overlay: true,
            snap_sizes: vec![[1280, 720], [1920, 1080], [800, 600]],
            border_color: [242, 190, 66, 255],
            fixed_size: None,
            color_picker_format: "$hex".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordSettings {
    pub output: RecordOutput,
    pub source: CaptureSource,
    pub codec: VideoCodec,
    /// 0 = smaller files, 1 = balanced, 2 = best quality (built-in MP4 encoder)
    pub quality_preset: u32,
    pub fps: u32,
    pub gif_fps: u32,
    pub quality: u32,
    pub preset: String,
    pub show_cursor: bool,
    pub record_system_audio: bool,
    pub record_microphone: bool,
    pub microphone_device: String,
    pub audio_bitrate_kbps: u32,
    pub duration_limit_s: f32,
    pub start_delay_s: f32,
    pub show_countdown: bool,
    pub gif_quality: i32,
    pub gif_dither: bool,
    pub gif_max_width: u32,
    pub fix_even_size: bool,
    pub show_region_border: bool,
    pub show_click_effects: bool,
    pub show_keystrokes: bool,
    pub instant_replay: bool,
    pub instant_replay_seconds: u32,
    pub extra_ffmpeg_args: String,
    pub convert_btv_to_mp4: bool,
    pub confirm_abort: bool,
}

impl Default for RecordSettings {
    fn default() -> Self {
        RecordSettings {
            output: RecordOutput::Mp4,
            source: CaptureSource::Auto,
            codec: VideoCodec::X264,
            quality_preset: 1,
            fps: 30,
            gif_fps: 15,
            quality: 23,
            preset: "veryfast".into(),
            show_cursor: true,
            record_system_audio: false,
            record_microphone: false,
            microphone_device: String::new(),
            audio_bitrate_kbps: 192,
            duration_limit_s: 0.0,
            start_delay_s: 0.0,
            show_countdown: true,
            gif_quality: 10,
            gif_dither: true,
            gif_max_width: 0,
            fix_even_size: true,
            show_region_border: true,
            show_click_effects: false,
            show_keystrokes: false,
            instant_replay: false,
            instant_replay_seconds: 30,
            extra_ffmpeg_args: String::new(),
            convert_btv_to_mp4: false,
            confirm_abort: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageSettings {
    pub format: ImageFormat,
    pub jpeg_quality: u8,
    pub png_max_compression: bool,
    pub auto_convert_large: bool,
    pub auto_convert_threshold_kb: u32,
    pub auto_convert_format: ImageFormat,
    pub thumbnail_width: u32,
    pub thumbnail_height: u32,
    pub thumbnail_suffix: String,
    pub thumbnail_only_if_larger: bool,
    pub effect_preset: String,
    pub effect_presets: Vec<crate::effects::EffectPreset>,
    pub beautifier: crate::effects::BeautifierOptions,
    pub file_exists: FileExistAction,
    pub embed_metadata: bool,
}

impl Default for ImageSettings {
    fn default() -> Self {
        ImageSettings {
            format: ImageFormat::Png,
            jpeg_quality: 92,
            png_max_compression: false,
            auto_convert_large: false,
            auto_convert_threshold_kb: 2048,
            auto_convert_format: ImageFormat::Jpeg,
            thumbnail_width: 200,
            thumbnail_height: 0,
            thumbnail_suffix: "-thumbnail".into(),
            thumbnail_only_if_larger: true,
            effect_preset: String::new(),
            effect_presets: crate::effects::default_presets(),
            beautifier: crate::effects::BeautifierOptions::default(),
            file_exists: FileExistAction::UniqueName,
            embed_metadata: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct NamingSettings {
    pub pattern: String,
    pub pattern_window: String,
    pub auto_increment: u64,
    pub max_title_len: u32,
    pub prompt_for_name: bool,
}

impl Default for NamingSettings {
    fn default() -> Self {
        NamingSettings { pattern: "%pn_%ra{10}".into(), pattern_window: "%pn_%ra{10}".into(), auto_increment: 0, max_title_len: 0, prompt_for_name: false }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ExternalAction {
    pub name: String,
    pub path: String,
    pub args: String,
    pub output_ext: String,
    pub extensions: String,
    pub hidden_window: bool,
    pub delete_input: bool,
    pub enabled: bool,
}

impl Default for ExternalAction {
    fn default() -> Self {
        ExternalAction { name: "New action".into(), path: String::new(), args: "\"%input\"".into(), output_ext: String::new(), extensions: String::new(), hidden_window: true, delete_input: false, enabled: false }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct WatchFolder {
    pub folder: String,
    pub filter: String,
    pub include_subdirs: bool,
    pub move_to_screenshots: bool,
    pub enabled: bool,
}

impl Default for WatchFolder {
    fn default() -> Self {
        WatchFolder { folder: String::new(), filter: "*.png;*.jpg".into(), include_subdirs: false, move_to_screenshots: false, enabled: true }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct QuickTask {
    pub name: String,
    pub tasks: Vec<AfterCaptureTask>,
    pub after_upload: Vec<AfterUploadTask>,
}

impl Default for QuickTask {
    fn default() -> Self {
        QuickTask { name: "New quick task".into(), tasks: vec![AfterCaptureTask::SaveImageToFile], after_upload: vec![] }
    }
}

fn default_quick_tasks() -> Vec<QuickTask> {
    use AfterCaptureTask as T;
    vec![
        QuickTask { name: "Save, Upload, Copy URL".into(), tasks: vec![T::SaveImageToFile, T::UploadImageToHost], after_upload: vec![AfterUploadTask::CopyURLToClipboard] },
        QuickTask { name: "Save, Copy image".into(), tasks: vec![T::SaveImageToFile, T::CopyImageToClipboard], after_upload: vec![] },
        QuickTask { name: "Save, Copy image file".into(), tasks: vec![T::SaveImageToFile, T::CopyFileToClipboard], after_upload: vec![] },
        QuickTask { name: "Annotate, Save, Upload, Copy URL".into(), tasks: vec![T::AnnotateImage, T::SaveImageToFile, T::UploadImageToHost], after_upload: vec![AfterUploadTask::CopyURLToClipboard] },
        QuickTask { name: "Pin to screen".into(), tasks: vec![T::PinToScreen], after_upload: vec![] },
        QuickTask { name: "Recognize text".into(), tasks: vec![T::DoOCR], after_upload: vec![] },
    ]
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct UploadSettings {
    pub image_destination: String,
    pub text_destination: String,
    pub file_destination: String,
    pub url_shortener: String,
    pub url_sharing: String,
    pub clipboard_url_format: String,
    pub clipboard_upload_url_contents: bool,
    pub clipboard_upload_shorten_url: bool,
    pub clipboard_upload_share_url: bool,
    pub clipboard_auto_index_folder: bool,
    pub file_upload_use_name_pattern: bool,
    pub file_upload_random_name: bool,
    pub uploader_filters: Vec<UploaderFilter>,
    pub text_format: String,
    pub text_ext: String,
    pub retry_count: u32,
    pub timeout_s: u32,
    pub before_upload_auto_close_s: u32,
}

impl Default for UploadSettings {
    fn default() -> Self {
        UploadSettings {
            image_destination: "Catbox".into(),
            text_destination: "Catbox".into(),
            file_destination: "Catbox".into(),
            url_shortener: "is.gd".into(),
            url_sharing: "Email".into(),
            clipboard_url_format: "$url".into(),
            clipboard_upload_url_contents: false,
            clipboard_upload_shorten_url: false,
            clipboard_upload_share_url: false,
            clipboard_auto_index_folder: false,
            file_upload_use_name_pattern: false,
            file_upload_random_name: false,
            uploader_filters: vec![],
            text_format: "text".into(),
            text_ext: "txt".into(),
            retry_count: 1,
            timeout_s: 120,
            before_upload_auto_close_s: 0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UploaderFilter {
    pub extensions: String,
    pub destination: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    pub language: String,
    pub theme: Theme,
    pub accent: [u8; 3],
    pub scale: f32,
    pub renderer: Renderer,
    pub show_thumbnails: bool,
    pub thumbnail_size: f32,
    pub reduce_motion: bool,
    pub window_size: [f32; 2],
    pub window_pos: Option<[f32; 2]>,
    pub list_view: bool,
    pub vsync: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        UiSettings {
            language: "auto".into(),
            theme: Theme::System,
            accent: [242, 190, 66],
            scale: 1.0,
            renderer: Renderer::Wgpu,
            show_thumbnails: true,
            thumbnail_size: 150.0,
            reduce_motion: false,
            window_size: [780.0, 520.0],
            window_pos: None,
            list_view: false,
            vsync: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolSettings {
    pub pin_opacity: f32,
    pub pin_shadow: bool,
    pub pin_border: bool,
    pub pin_top_most: bool,
    pub pin_keep_center_on_zoom: bool,
    pub color_formats: Vec<String>,
    pub recent_colors: Vec<[u8; 4]>,
    pub ai_provider: String,
    pub ai_api_key: String,
    pub ai_model: String,
    pub ai_base_url: String,
    pub ai_prompt: String,
    pub ocr_service_links: Vec<(String, String)>,
    pub indexer_output: String,
    pub indexer_max_depth: u32,
    pub indexer_show_sizes: bool,
    pub indexer_skip_hidden: bool,
    pub combiner_vertical: bool,
    pub combiner_spacing: u32,
    pub combiner_align: u8,
    pub combiner_background: [u8; 4],
    pub splitter_rows: u32,
    pub splitter_cols: u32,
    pub thumbnailer_width: u32,
    pub thumbnailer_height: u32,
    pub video_thumbs_count: u32,
    pub video_thumbs_columns: u32,
    pub video_thumbs_combine: bool,
    pub video_converter_args: String,
    pub qr_size: u32,
    pub borderless_last_title: String,
    pub monitor_test_pattern: u32,
}

impl Default for ToolSettings {
    fn default() -> Self {
        ToolSettings {
            pin_opacity: 1.0,
            pin_shadow: true,
            pin_border: true,
            pin_top_most: true,
            pin_keep_center_on_zoom: true,
            color_formats: vec!["$hex".into(), "rgb($r, $g, $b)".into(), "hsv($h, $s%, $v%)".into()],
            recent_colors: vec![],
            ai_provider: "OpenAI".into(),
            ai_api_key: String::new(),
            ai_model: "gpt-4o-mini".into(),
            ai_base_url: String::new(),
            ai_prompt: "Describe this image in detail. If it contains text, transcribe it.".into(),
            ocr_service_links: vec![
                ("Google Translate".into(), "https://translate.google.com/?sl=auto&tl=en&text={0}".into()),
                ("Google Search".into(), "https://www.google.com/search?q={0}".into()),
                ("DeepL".into(), "https://www.deepl.com/translator#auto/en/{0}".into()),
            ],
            indexer_output: "html".into(),
            indexer_max_depth: 0,
            indexer_show_sizes: true,
            indexer_skip_hidden: true,
            combiner_vertical: true,
            combiner_spacing: 0,
            combiner_align: 0,
            combiner_background: [0, 0, 0, 0],
            splitter_rows: 2,
            splitter_cols: 2,
            thumbnailer_width: 200,
            thumbnailer_height: 0,
            video_thumbs_count: 9,
            video_thumbs_columns: 3,
            video_thumbs_combine: true,
            video_converter_args: "-c:v libx264 -preset medium -crf 23 -c:a aac -b:a 128k".into(),
            qr_size: 300,
            borderless_last_title: String::new(),
            monitor_test_pattern: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct HistorySettings {
    pub enabled: bool,
    pub max_items: usize,
    pub remember_search: bool,
}

impl Default for HistorySettings {
    fn default() -> Self {
        HistorySettings { enabled: true, max_items: 0, remember_search: false }
    }
}

// ---------------------------------------------------------------- root

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub general: GeneralSettings,
    pub capture: CaptureSettings,
    pub region: RegionSettings,
    pub record: RecordSettings,
    pub image: ImageSettings,
    pub naming: NamingSettings,
    pub after_capture: Vec<AfterCaptureTask>,
    pub after_upload: Vec<AfterUploadTask>,
    pub workflows: Vec<Workflow>,
    pub actions: Vec<ExternalAction>,
    pub watch_folders: Vec<WatchFolder>,
    pub quick_tasks: Vec<QuickTask>,
    pub upload: UploadSettings,
    pub ui: UiSettings,
    pub tools: ToolSettings,
    pub history: HistorySettings,
    pub accounts: crate::upload::Accounts,
    pub custom_uploaders: Vec<crate::upload::custom::CustomUploader>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            version: 1,
            general: GeneralSettings::default(),
            capture: CaptureSettings::default(),
            region: RegionSettings::default(),
            record: RecordSettings::default(),
            image: ImageSettings::default(),
            naming: NamingSettings::default(),
            after_capture: vec![AfterCaptureTask::CopyImageToClipboard, AfterCaptureTask::SaveImageToFile],
            after_upload: vec![AfterUploadTask::CopyURLToClipboard],
            workflows: default_workflows(),
            actions: vec![],
            watch_folders: vec![],
            quick_tasks: default_quick_tasks(),
            upload: UploadSettings::default(),
            ui: UiSettings::default(),
            tools: ToolSettings::default(),
            history: HistorySettings::default(),
            accounts: Default::default(),
            custom_uploaders: crate::upload::custom::builtin_presets(),
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Config {
        match std::fs::read_to_string(path) {
            Ok(s) => match serde_json::from_str::<Config>(&s) {
                Ok(mut c) => {
                    // make sure built-in presets exist after upgrades
                    for p in crate::upload::custom::builtin_presets() {
                        if !c.custom_uploaders.iter().any(|u| u.name == p.name) {
                            c.custom_uploaders.push(p);
                        }
                    }
                    c
                }
                Err(e) => {
                    log::warn(&format!("Config parse error ({e}); keeping a backup and using defaults"));
                    let _ = std::fs::copy(path, path.with_extension("json.broken"));
                    Config::default()
                }
            },
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let s = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // atomic write: never leave a half-written config behind
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, s).map_err(|e| e.to_string())?;
        if path.exists() {
            let _ = std::fs::copy(path, path.with_extension("json.bak"));
        }
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }

    pub fn ui_language(&self) -> String {
        self.ui.language.clone()
    }

    pub fn screenshots_root(&self) -> PathBuf {
        if self.general.screenshots_folder.trim().is_empty() {
            crate::paths::default_screenshots_dir()
        } else {
            PathBuf::from(&self.general.screenshots_folder)
        }
    }
}

/// Effective settings for one task: global settings merged with workflow overrides.
#[derive(Clone)]
pub struct TaskSettings {
    pub cfg: Config,
    pub after_capture: Vec<AfterCaptureTask>,
    pub after_upload: Vec<AfterUploadTask>,
    pub image_destination: String,
    pub file_destination: String,
    pub screenshots_folder: PathBuf,
    pub name_pattern: String,
    pub effect_preset: String,
    pub show_cursor: bool,
    pub delay_s: f32,
}

impl TaskSettings {
    pub fn new(cfg: &Config, ov: Option<&TaskOverride>) -> Self {
        let mut ts = TaskSettings {
            cfg: cfg.clone(),
            after_capture: cfg.after_capture.clone(),
            after_upload: cfg.after_upload.clone(),
            image_destination: cfg.upload.image_destination.clone(),
            file_destination: cfg.upload.file_destination.clone(),
            screenshots_folder: cfg.screenshots_root(),
            name_pattern: cfg.naming.pattern.clone(),
            effect_preset: cfg.image.effect_preset.clone(),
            show_cursor: cfg.capture.show_cursor,
            delay_s: cfg.capture.delay_s,
        };
        if let Some(o) = ov.filter(|o| o.enabled) {
            ts.after_capture = o.after_capture.clone();
            ts.after_upload = o.after_upload.clone();
            if let Some(d) = &o.image_destination {
                ts.image_destination = d.clone();
            }
            if let Some(d) = &o.file_destination {
                ts.file_destination = d.clone();
            }
            if let Some(d) = o.screenshots_folder.as_ref().filter(|s| !s.is_empty()) {
                ts.screenshots_folder = PathBuf::from(d);
            }
            if let Some(p) = o.name_pattern.as_ref().filter(|s| !s.is_empty()) {
                ts.name_pattern = p.clone();
            }
            if let Some(p) = &o.image_effect_preset {
                ts.effect_preset = p.clone();
            }
            if let Some(c) = o.show_cursor {
                ts.show_cursor = c;
            }
            if let Some(d) = o.capture_delay {
                ts.delay_s = d;
            }
        }
        ts
    }

    pub fn has(&self, t: AfterCaptureTask) -> bool {
        self.after_capture.contains(&t)
    }
    pub fn has_up(&self, t: AfterUploadTask) -> bool {
        self.after_upload.contains(&t)
    }
}

pub mod log {
    use parking_lot::Mutex;
    use std::io::Write;
    static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn push(level: &str, msg: &str) {
        let line = format!("{} [{level}] {msg}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"));
        eprintln!("{line}");
        if let Some(p) = crate::paths::log_file() {
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
                let _ = writeln!(f, "{line}");
            }
        }
        let mut l = LOG.lock();
        l.push(line);
        if l.len() > 2000 {
            l.drain(..500);
        }
    }
    pub fn info(msg: &str) {
        push("INFO", msg)
    }
    pub fn warn(msg: &str) {
        push("WARN", msg)
    }
    pub fn error(msg: &str) {
        push("ERROR", msg)
    }
    pub fn lines() -> Vec<String> {
        LOG.lock().clone()
    }

    /// Forwards warnings/errors from libraries (egui, glow, winit...) into our log.
    struct Bridge;
    impl ::log::Log for Bridge {
        fn enabled(&self, m: &::log::Metadata) -> bool {
            m.level() <= ::log::Level::Warn
        }
        fn log(&self, r: &::log::Record) {
            if self.enabled(r.metadata()) {
                push(if r.level() == ::log::Level::Error { "ERROR" } else { "WARN" }, &format!("{}: {}", r.target(), r.args()));
            }
        }
        fn flush(&self) {}
    }
    static BRIDGE: Bridge = Bridge;
    pub fn install_bridge() {
        let _ = ::log::set_logger(&BRIDGE).map(|_| ::log::set_max_level(::log::LevelFilter::Warn));
    }
}
