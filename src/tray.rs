//! Notification area (tray) icon and its menu.

use crate::config::Action;
use crate::i18n::t;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Clone, Copy, Debug)]
pub enum TrayClick {
    Left,
    Double,
    Middle,
}

pub struct Tray {
    icon: TrayIcon,
    pub hotkeys_item: CheckMenuItem,
    recording: bool,
}

fn icon(recording: bool) -> Option<Icon> {
    let s = 32;
    Icon::from_rgba(crate::icon::emblem_rgba(s, recording), s, s).ok()
}

fn item(a: Action) -> MenuItem {
    MenuItem::with_id(format!("{a:?}"), t(a.label()), true, None)
}

fn sub(title: &str, actions: &[Action]) -> Submenu {
    let s = Submenu::new(title, true);
    for &a in actions {
        let _ = s.append(&item(a));
    }
    s
}

impl Tray {
    pub fn new(on_action: impl Fn(Action) + Send + Sync + 'static, on_click: impl Fn(TrayClick) + Send + Sync + 'static, hotkeys_disabled: bool) -> Result<Self, String> {
        use Action::*;
        let menu = Menu::new();
        let capture = sub(t("Capture"), &[RectangleRegion, PrintScreen, ActiveWindow, ActiveMonitor, LastRegion, CustomRegion, ScrollingCapture, TextCapture, DelayedRegion, AutoCapture]);
        let record = sub(t("Screen record"), &[ScreenRecorder, ScreenRecorderGIF, ScreenRecorderLossless, ScreenRecorderActiveWindow, StopScreenRecording, InstantReplaySave]);
        let upload = sub(t("Upload"), &[FileUpload, FolderUpload, ClipboardUpload, UploadText, UploadURL, ShortenURL, DragDropUpload]);
        let tools = sub(
            t("Tools"),
            &[ScreenColorPicker, ColorPicker, Ruler, ImageEditor, ImageEffects, ImageBeautifier, PinToScreenFromScreen, PinToScreenFromClipboard, OCR, QRCode, QRCodeDecodeFromScreen, HashCheck, ImageCombiner, ImageSplitter, ImageThumbnailer, ImageConverter, VideoConverter, VideoThumbnailer, VideoPlayer, AnalyzeImage, Metadata, IndexFolder, ClipboardViewer, BorderlessWindow, InspectWindow, MonitorTest],
        );
        let hotkeys_item = CheckMenuItem::with_id(format!("{DisableHotkeys:?}"), t("Disable hotkeys"), true, hotkeys_disabled, Option::None);
        let sep = PredefinedMenuItem::separator();
        let _ = menu.append_items(&[
            &capture,
            &record,
            &upload,
            &tools,
            &sep,
            &item(OpenMainWindow),
            &item(OpenScreenshotsFolder),
            &item(OpenHistory),
            &item(OpenSettings),
            &hotkeys_item,
            &PredefinedMenuItem::separator(),
            &item(ExitShareX),
        ]);
        MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
            if let Some(a) = Action::ALL.iter().find(|a| format!("{a:?}") == e.id.0) {
                on_action(*a);
            }
        }));
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| match e {
            TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => on_click(TrayClick::Left),
            TrayIconEvent::Click { button: MouseButton::Middle, button_state: MouseButtonState::Up, .. } => on_click(TrayClick::Middle),
            TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => on_click(TrayClick::Double),
            _ => {}
        }));
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("BTShareX")
            .with_icon(icon(false).ok_or("icon")?)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Tray { icon, hotkeys_item, recording: false })
    }

    pub fn set_recording(&mut self, rec: bool, tooltip: &str) {
        if rec != self.recording {
            self.recording = rec;
            let _ = self.icon.set_icon(icon(rec));
        }
        let _ = self.icon.set_tooltip(Some(if tooltip.is_empty() { "BTShareX" } else { tooltip }));
    }

    pub fn set_visible(&self, v: bool) {
        let _ = self.icon.set_visible(v);
    }
}
