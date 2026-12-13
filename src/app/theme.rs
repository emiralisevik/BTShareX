//! Visual system.
//!
//! Warm monochrome surfaces (bone white / warm charcoal), hairline dividers and crisp
//! 6-8 px corners. Colour is reserved for meaning: muted pastel tags for state
//! (red = recording/error, green = done, amber = working, blue = selection/info).
//! Type: Segoe UI Variable for UI, Sitka (serif) for the few headings, Cascadia Mono for
//! key caps and metadata - all shipped with Windows, so nothing is bundled.

use crate::config::{Config, Theme};
use egui::{Color32, CornerRadius, FontFamily, FontId, RichText, Stroke};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy)]
pub struct Tokens {
    pub dark: bool,
    pub canvas: Color32,
    pub panel: Color32,
    pub surface: Color32,
    pub hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub primary_bg: Color32,
    pub primary_fg: Color32,
    pub selected_bg: Color32,
    pub selected_fg: Color32,
    pub red: (Color32, Color32),
    pub green: (Color32, Color32),
    pub amber: (Color32, Color32),
    pub blue: (Color32, Color32),
}

const fn c(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub const LIGHT: Tokens = Tokens {
    dark: false,
    canvas: c(247, 246, 243),
    panel: c(251, 251, 250),
    surface: c(255, 255, 255),
    hover: c(239, 238, 234),
    border: c(234, 234, 232),
    text: c(47, 52, 55),
    muted: c(120, 119, 116),
    faint: c(165, 163, 158),
    primary_bg: c(17, 17, 17),
    primary_fg: c(255, 255, 255),
    selected_bg: c(225, 243, 254),
    selected_fg: c(31, 108, 159),
    red: (c(253, 235, 236), c(159, 47, 45)),
    green: (c(237, 243, 236), c(52, 101, 56)),
    amber: (c(251, 243, 219), c(149, 100, 0)),
    blue: (c(225, 243, 254), c(31, 108, 159)),
};

pub const DARK: Tokens = Tokens {
    dark: true,
    canvas: c(22, 22, 21),
    panel: c(27, 27, 26),
    surface: c(33, 33, 32),
    hover: c(42, 42, 40),
    border: c(46, 46, 44),
    text: c(233, 231, 227),
    muted: c(150, 147, 141),
    faint: c(108, 106, 101),
    primary_bg: c(236, 234, 230),
    primary_fg: c(22, 22, 21),
    selected_bg: c(30, 47, 61),
    selected_fg: c(140, 196, 236),
    red: (c(58, 33, 32), c(241, 167, 162)),
    green: (c(31, 46, 34), c(156, 203, 159)),
    amber: (c(54, 44, 22), c(226, 190, 107)),
    blue: (c(30, 47, 61), c(140, 196, 236)),
};

static DARK_MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Accent for focus/selection in the current theme.
pub fn accent() -> Color32 {
    if DARK_MODE.load(std::sync::atomic::Ordering::Relaxed) {
        DARK.selected_fg
    } else {
        LIGHT.selected_fg
    }
}

pub fn tokens(ctx: &egui::Context) -> Tokens {
    if ctx.style().visuals.dark_mode {
        DARK
    } else {
        LIGHT
    }
}

pub fn icon_data() -> Arc<egui::IconData> {
    static ICON: OnceLock<Arc<egui::IconData>> = OnceLock::new();
    ICON.get_or_init(|| {
        let s = 64;
        Arc::new(egui::IconData { rgba: crate::icon::emblem_rgba(s, false), width: s, height: s })
    }).clone()
}

pub fn wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup};

    let mut options = WgpuConfiguration::default();
    if let WgpuSetup::CreateNew(setup) = &mut options.wgpu_setup {
        let default_descriptor = setup.device_descriptor.clone();
        setup.device_descriptor = Arc::new(move |adapter| {
            let mut descriptor = default_descriptor(adapter);
            descriptor.memory_hints = wgpu::MemoryHints::MemoryUsage;
            descriptor
        });
        if setup.instance_descriptor.backends == wgpu::Backends::VULKAN {
            // egui-wgpu already enumerates adapters. Reuse that list so wgpu
            // does not query both graphics drivers a second time.
            let preference = setup.power_preference;
            setup.native_adapter_selector = Some(Arc::new(move |adapters, surface| {
                // Probe presentation support in preference order. On hybrid laptops,
                // consulting the discrete driver's surface can wake a sleeping GPU.
                let mut ranked: Vec<_> = adapters.iter().collect();
                ranked.sort_by_key(|adapter| {
                    use wgpu::{DeviceType, PowerPreference};
                    match (preference, adapter.get_info().device_type) {
                        (PowerPreference::None, _) => 0,
                        (PowerPreference::LowPower, DeviceType::IntegratedGpu)
                        | (PowerPreference::HighPerformance, DeviceType::DiscreteGpu) => 1,
                        (_, DeviceType::IntegratedGpu | DeviceType::DiscreteGpu) => 2,
                        (_, DeviceType::Other) => 3,
                        (_, DeviceType::VirtualGpu) => 4,
                        (_, DeviceType::Cpu) => 5,
                    }
                });
                ranked.into_iter()
                    .find(|adapter| surface.is_none_or(|surface| adapter.is_surface_supported(surface)))
                    .cloned()
                    .ok_or_else(|| "No Vulkan adapter supports the window".to_owned())
            }));
        }
    }
    options
}

pub fn system_dark() -> bool {
    use windows::core::w;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

    let mut value = 0u32;
    let mut len = size_of::<u32>() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut len),
        )
    };
    result == ERROR_SUCCESS && value == 0
}

pub fn serif() -> FontFamily {
    FontFamily::Name("serif".into())
}

/// Editorial heading in the serif face.
pub fn heading(text: &str, size: f32) -> RichText {
    RichText::new(text).family(serif()).size(size)
}

pub fn apply(ctx: &egui::Context, cfg: &Config) {
    let dark = match cfg.ui.theme {
        Theme::Light => false,
        Theme::Dark => true,
        Theme::System => system_dark(),
    };
    DARK_MODE.store(dark, std::sync::atomic::Ordering::Relaxed);
    let tk = if dark { DARK } else { LIGHT };
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = tk.panel;
    v.window_fill = tk.surface;
    v.extreme_bg_color = tk.surface;
    v.faint_bg_color = tk.canvas;
    v.code_bg_color = tk.canvas;
    v.override_text_color = Some(tk.text);
    v.window_corner_radius = CornerRadius::same(8);
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_stroke = Stroke::new(1.0, tk.border);
    v.window_shadow = egui::epaint::Shadow { offset: [0, 6], blur: 24, spread: 0, color: Color32::from_black_alpha(if dark { 70 } else { 14 }) };
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(if dark { 60 } else { 12 }) };
    v.selection.bg_fill = tk.selected_bg;
    v.selection.stroke = Stroke::new(1.0, tk.selected_fg);
    v.hyperlink_color = tk.selected_fg;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, tk.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, tk.text);
    for (w, fill) in [(&mut v.widgets.inactive, tk.surface), (&mut v.widgets.hovered, tk.hover), (&mut v.widgets.active, tk.hover), (&mut v.widgets.open, tk.hover)] {
        w.corner_radius = CornerRadius::same(6);
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0, tk.border);
        w.fg_stroke = Stroke::new(1.0, tk.text);
        w.expansion = 0.0;
    }
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, tk.border);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, tk.faint);
    v.widgets.active.bg_stroke = Stroke::new(1.0, tk.muted);
    v.slider_trailing_fill = true;
    v.striped = false;
    v.indent_has_left_vline = false;
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.spacing.interact_size.y = 26.0;
        s.spacing.window_margin = egui::Margin::same(14);
        s.spacing.menu_margin = egui::Margin::same(6);
        s.spacing.indent = 14.0;
        s.spacing.slider_width = 160.0;
        s.animation_time = if cfg.ui.reduce_motion || cfg.general.low_resource_mode { 0.0 } else { 0.06 };
        s.text_styles.insert(egui::TextStyle::Heading, FontId::new(22.0, serif()));
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(13.0));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(13.0));
        s.text_styles.insert(egui::TextStyle::Small, FontId::proportional(11.5));
        s.text_styles.insert(egui::TextStyle::Monospace, FontId::monospace(12.0));
    });
    ctx.set_zoom_factor(cfg.ui.scale.clamp(0.6, 2.5));
}

/// Maps a Windows font file read-only. The pages are file-backed and shared with every other
/// app using the font, so they don't count as BTShareX's own memory. Mapped once per file.
fn read_font(file: &str) -> Option<&'static [u8]> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static MAPS: OnceLock<Mutex<HashMap<String, &'static [u8]>>> = OnceLock::new();
    static FONT_DIR: OnceLock<std::path::PathBuf> = OnceLock::new();
    let mut maps = MAPS.get_or_init(|| Mutex::new(HashMap::new())).lock().ok()?;
    if let Some(&data) = maps.get(file) {
        return Some(data);
    }
    let dir = FONT_DIR.get_or_init(|| {
        std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts")
    });
    let (ptr, len) = crate::platform::map_file_readonly(&dir.join(file))?;
    let data = unsafe { std::slice::from_raw_parts(ptr, len) };
    maps.insert(file.to_string(), data);
    Some(data)
}

/// Installs Windows' own fonts (plus script fonts for the chosen language).
pub fn install_fonts(ctx: &egui::Context, lang: &str) {
    let mut fonts = egui::FontDefinitions::default();
    let mut add = |name: &str, files: &[(&str, u32)], fams: &[FontFamily], first: bool| {
        for (f, idx) in files {
            if let Some(data) = read_font(f) {
                let mut fd = egui::FontData::from_static(data);
                fd.index = *idx;
                fonts.font_data.insert(name.to_string(), std::sync::Arc::new(fd));
                for fam in fams {
                    let list = fonts.families.entry(fam.clone()).or_default();
                    if first {
                        list.insert(0, name.to_string());
                    } else {
                        list.push(name.to_string());
                    }
                }
                return;
            }
        }
    };
    add("ui", &[("SegUIVar.ttf", 0), ("segoeui.ttf", 0)], &[FontFamily::Proportional], true);
    add("mono", &[("CascadiaMono.ttf", 0), ("consola.ttf", 0)], &[FontFamily::Monospace], true);
    // always available: Arabic, Persian, Hebrew, Chinese (SC/TC), Japanese, Korean, Hindi
    add("pre-arabic-hebrew", &[("segoeui.ttf", 0), ("tahoma.ttf", 0)], &[FontFamily::Proportional, FontFamily::Monospace], false);
    add("pre-cjk", &[("msyh.ttc", 0), ("msjh.ttc", 0), ("YuGothM.ttc", 0), ("meiryo.ttc", 0)], &[FontFamily::Proportional, FontFamily::Monospace], false);
    add("pre-korean", &[("malgun.ttf", 0), ("gulim.ttc", 0)], &[FontFamily::Proportional, FontFamily::Monospace], false);
    add("pre-hindi", &[("Nirmala.ttf", 0), ("Nirmala.ttc", 0), ("mangal.ttf", 0)], &[FontFamily::Proportional, FontFamily::Monospace], false);
    for (f, i) in crate::i18n::extra_fonts(lang) {
        add(&format!("lang-{f}"), &[(f, *i)], &[FontFamily::Proportional, FontFamily::Monospace], false);
    }
    // serif headings: Sitka, falling back to the UI chain
    let mut serif_list = Vec::new();
    if let Some(data) = read_font("SitkaVF.ttf").or_else(|| read_font("Sitka.ttc")).or_else(|| read_font("georgia.ttf")) {
        fonts.font_data.insert("serif".into(), std::sync::Arc::new(egui::FontData::from_static(data)));
        serif_list.push("serif".to_string());
    }
    serif_list.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(serif(), serif_list);
    ctx.set_fonts(fonts);
}

/// Small uppercase status tag (pastel background).
pub fn tag(ui: &mut egui::Ui, text: &str, colors: (Color32, Color32)) {
    let galley = ui.painter().layout_no_wrap(text.to_uppercase(), FontId::proportional(10.0), colors.1);
    let size = galley.size() + egui::vec2(12.0, 6.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect_filled(rect, 9.0, colors.0);
    ui.painter().galley(rect.min + egui::vec2(6.0, 3.0), galley, colors.1);
}

/// Renders a hotkey as physical key caps.
pub fn keycaps(ui: &mut egui::Ui, hk: &crate::config::Hotkey) {
    let tk = tokens(ui.ctx());
    if !hk.is_set() {
        ui.label(RichText::new(crate::i18n::t("Not set")).color(tk.faint).size(12.0));
        return;
    }
    let s = hk.to_string();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        for part in s.split(" + ") {
            let galley = ui.painter().layout_no_wrap(part.to_string(), FontId::monospace(11.5), tk.text);
            let size = galley.size() + egui::vec2(12.0, 7.0);
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            ui.painter().rect(rect, 4.0, tk.canvas, Stroke::new(1.0, tk.border), egui::StrokeKind::Inside);
            ui.painter().line_segment([rect.left_bottom() + egui::vec2(2.0, -0.5), rect.right_bottom() + egui::vec2(-2.0, -0.5)], Stroke::new(1.0, tk.faint.gamma_multiply(0.6)));
            ui.painter().galley(rect.min + egui::vec2(6.0, 3.0), galley, tk.text);
        }
    });
}

/// Primary (filled, monochrome) button.
pub fn primary(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let tk = tokens(ui.ctx());
    ui.add(egui::Button::new(RichText::new(text).color(tk.primary_fg)).fill(tk.primary_bg).stroke(Stroke::NONE).corner_radius(6).min_size(egui::vec2(0.0, 28.0)))
}

/// Hairline divider.
pub fn divider(ui: &mut egui::Ui) {
    let tk = tokens(ui.ctx());
    let r = ui.available_rect_before_wrap();
    let y = ui.cursor().min.y + 0.5;
    ui.painter().hline(r.x_range(), y, Stroke::new(1.0, tk.border));
    ui.add_space(1.0);
}
