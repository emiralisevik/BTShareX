use super::{editor::*, geometry, raster::*, *};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct BeautifierOptions {
    /// Clear space around the card. Smart padding adds the sampled edge color inside the card.
    pub margin: u32,
    pub padding: u32,
    pub smart_padding: bool,
    pub auto_crop: bool,
    pub trim_tolerance: u8,
    pub radius: u32,
    pub background: Backdrop,
    pub background_color: Color,
    pub gradient: Gradient,
    pub image_path: String,
    pub shadow_radius: u32,
    pub shadow_opacity: f32,
    pub shadow_offset: [i32; 2],
    pub shadow_color: Color,
    pub aspect_ratio: AspectRatio,
    pub window_frame: bool,
}
impl Default for BeautifierOptions {
    fn default() -> Self {
        Self {
            margin: 24,
            padding: 64,
            smart_padding: false,
            auto_crop: false,
            trim_tolerance: 0,
            radius: 12,
            background: Backdrop::Gradient,
            background_color: [34, 34, 34, 255],
            gradient: Gradient::default(),
            image_path: String::new(),
            shadow_radius: 24,
            shadow_opacity: 0.38,
            shadow_offset: [0, 8],
            shadow_color: BLACK,
            aspect_ratio: AspectRatio::None,
            window_frame: false,
        }
    }
}

pub fn beautify(img: &RgbaImage, o: &BeautifierOptions) -> RgbaImage {
    if img.width() == 0 || img.height() == 0 {
        return img.clone();
    }
    let edge = img.get_pixel(0, 0).0;
    let mut card = if o.auto_crop || o.smart_padding {
        geometry::trim(img.clone(), [true; 4], 0, o.trim_tolerance)
    } else {
        img.clone()
    };
    let inset = if o.smart_padding {
        i64::from(o.padding)
    } else {
        0
    };
    let outer = i64::from(o.margin)
        + if o.smart_padding {
            0
        } else {
            i64::from(o.padding)
        };
    let title = if o.window_frame { 32 } else { 0 };
    let Some((cw, ch)) = dimensions(
        i64::from(card.width()) + 2 * inset,
        i64::from(card.height()) + 2 * inset + title,
    ) else {
        return img.clone();
    };
    let Some((mut w, mut h)) = dimensions(i64::from(cw) + 2 * outer, i64::from(ch) + 2 * outer)
    else {
        return img.clone();
    };
    let ratio = match o.aspect_ratio {
        AspectRatio::None => None,
        AspectRatio::Landscape16x9 => Some([16, 9]),
        AspectRatio::Landscape4x3 => Some([4, 3]),
        AspectRatio::Square => Some([1, 1]),
        AspectRatio::Portrait4x5 => Some([4, 5]),
        AspectRatio::Portrait9x16 => Some([9, 16]),
        AspectRatio::Landscape3x2 => Some([3, 2]),
    };
    if let Some(ratio) = ratio {
        let Some(size) = geometry::proportions(w, h, ratio, true) else {
            return img.clone();
        };
        (w, h) = size;
    }
    if inset > 0 || title > 0 {
        card = canvas(
            &card,
            cw,
            ch,
            inset,
            inset + title,
            if o.smart_padding { edge } else { CLEAR },
        );
    }
    if o.window_frame {
        let bar_color = [41, 43, 51, 255];
        for (x, y, p) in card
            .enumerate_pixels_mut()
            .take(cw as usize * title as usize)
        {
            let mut c = bar_color;
            for (center, dot) in [
                (16., [255, 95, 87, 255]),
                (34., [255, 189, 46, 255]),
                (52., [39, 201, 63, 255]),
            ] {
                let d = (x as f32 + 0.5 - center).hypot(y as f32 + 0.5 - 16.);
                c = over(c, opacity(dot, (6. - d).clamp(0., 1.)));
            }
            p.0 = c;
        }
    }
    card = geometry::rounded(card, o.radius);
    let mut layer = canvas(
        &card,
        w,
        h,
        i64::from((w - cw) / 2),
        i64::from((h - ch) / 2),
        CLEAR,
    );
    drop(card);
    if o.shadow_opacity > 0. && o.shadow_color[3] > 0 {
        layer = filters::shadow(
            layer,
            o.shadow_radius,
            o.shadow_opacity.clamp(0., 1.),
            o.shadow_offset,
            o.shadow_color,
            false,
        );
    }
    match o.background {
        Backdrop::Transparent => layer,
        Backdrop::Solid => {
            paint(&mut layer, |_, _, p| over(o.background_color, p));
            layer
        }
        Backdrop::Gradient => {
            let mut bg = raster::gradient(w, h, &o.gradient);
            overlay(&mut bg, &layer, 0, 0);
            bg
        }
        Backdrop::Image => {
            if let Some(bg) = load(&o.image_path) {
                let mut bg = geometry::cover(&bg, w, h);
                overlay(&mut bg, &layer, 0, 0);
                bg
            } else {
                layer
            }
        }
    }
}
pub fn beautifier_ui(ui: &mut egui::Ui, o: &mut BeautifierOptions) -> bool {
    let mut c = number(ui, &mut o.margin, "Margin", 0..=1024);
    c |= number(ui, &mut o.padding, "Padding", 0..=1024);
    c |= flag(
        ui,
        &mut o.smart_padding,
        "Smart padding (sample edge color)",
    );
    c |= flag(ui, &mut o.auto_crop, "Trim uniform edges");
    if o.auto_crop || o.smart_padding {
        c |= number(ui, &mut o.trim_tolerance, "Trim tolerance", 0..=255);
    }
    c |= number(ui, &mut o.radius, "Corner radius", 0..=1024);
    c |= choice(ui, &mut o.aspect_ratio, "Aspect ratio");
    c |= flag(ui, &mut o.window_frame, "Window title bar");
    c |= choice(ui, &mut o.background, "Background");
    match o.background {
        Backdrop::Solid => c |= color(ui, &mut o.background_color, "Background color"),
        Backdrop::Image => c |= line(ui, &mut o.image_path, "Background image path"),
        Backdrop::Gradient => c |= editor::gradient(ui, &mut o.gradient),
        Backdrop::Transparent => (),
    }
    c |= number(ui, &mut o.shadow_opacity, "Shadow opacity", 0.0..=1.0);
    if o.shadow_opacity > 0. {
        c |= number(ui, &mut o.shadow_radius, "Shadow radius", 0..=256);
        c |= pair(ui, &mut o.shadow_offset, "Shadow X / Y");
        c |= color(ui, &mut o.shadow_color, "Shadow color");
    }
    c
}
