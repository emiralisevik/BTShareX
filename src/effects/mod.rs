//! ShareX-compatible image effects on straight-alpha sRGB buffers.
//! Preset JSON uses stable, internally tagged effect names and accepts omitted parameters.
use eframe::egui;
use image::RgbaImage;
use serde::{Deserialize, Serialize};

mod adjustments;
mod beautifier;
mod drawings;
mod editor;
mod filters;
mod geometry;
mod raster;
pub use beautifier::{beautifier_ui, beautify, BeautifierOptions};
pub use editor::presets_ui;

pub type Color = [u8; 4];
const BLACK: Color = [0, 0, 0, 255];
const WHITE: Color = [255; 4];
const CLEAR: Color = [0; 4];
const IDENTITY: [[f32; 5]; 4] = [
    [1., 0., 0., 0., 0.],
    [0., 1., 0., 0., 0.],
    [0., 0., 1., 0., 0.],
    [0., 0., 0., 1., 0.],
];

trait Choice: Copy + PartialEq + 'static {
    fn choices() -> &'static [(Self, &'static str)];
}
macro_rules! choices {
    ($name:ident { $($v:ident => $label:literal),+ }) => {
        #[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
        pub enum $name { $($v),+ }
        impl Choice for $name {
            fn choices() -> &'static [(Self, &'static str)] { &[$((Self::$v,$label)),+] }
        }
    };
}
choices!(Placement { TopLeft=>"Top left", TopCenter=>"Top center", TopRight=>"Top right",
    CenterLeft=>"Center left", Center=>"Center", CenterRight=>"Center right",
    BottomLeft=>"Bottom left", BottomCenter=>"Bottom center", BottomRight=>"Bottom right" });
choices!(ImageSizeMode { Original=>"Original size", Absolute=>"Pixels", PercentOfWatermark=>"% of watermark", PercentOfCanvas=>"% of canvas" });
choices!(ResizeMode { Stretch=>"Exact dimensions", Fit=>"Fit within bounds", Cover=>"Fill and crop" });
choices!(ResizeWhen { Always=>"Always", IfBigger=>"If bigger", IfSmaller=>"If smaller" });
choices!(Backdrop { Gradient=>"Gradient", Solid=>"Solid color", Image=>"Image", Transparent=>"Transparent" });
choices!(AspectRatio { None=>"Original", Landscape16x9=>"16:9", Landscape4x3=>"4:3", Square=>"1:1", Portrait4x5=>"4:5", Portrait9x16=>"9:16", Landscape3x2=>"3:2" });

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct GradientStop {
    pub position: f32,
    pub color: Color,
}
impl Default for GradientStop {
    fn default() -> Self {
        Self {
            position: 0.,
            color: [56, 122, 245, 255],
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Gradient {
    pub angle: f32,
    pub stops: Vec<GradientStop>,
}
impl Default for Gradient {
    fn default() -> Self {
        Self {
            angle: 35.,
            stops: vec![
                GradientStop::default(),
                GradientStop {
                    position: 1.,
                    color: [143, 72, 218, 255],
                },
            ],
        }
    }
}

// One catalog drives the wire defaults, add menu, parameter controls and renderer dispatch.
// The private records let serde fill missing fields from the same defaults as the editor.
macro_rules! catalog {
    ($( $group:ident $category:literal { $( $variant:ident $name:literal {
        $( $field:ident : $ty:ty = $default:expr => $widget:ident($($arg:expr),*) ),* $(,)?
    } )+ })+) => {
        #[derive(Clone, Debug, Serialize, Deserialize)]
        #[serde(tag = "type", from = "StoredEffect")]
        pub enum Effect { $($( $variant { $( $field: $ty ),* }, )+)+ }
        mod stored {
            use super::*;
            $($( #[derive(Deserialize)]
            #[serde(default)]
            pub(super) struct $variant { $(pub(super) $field: $ty),* }
            impl Default for $variant {
                fn default() -> Self { Self { $($field: $default),* } }
            } )+)+
        }
        #[derive(Deserialize)]
        #[serde(tag = "type")]
        enum StoredEffect { $($( $variant(stored::$variant), )+)+ }
        impl From<StoredEffect> for Effect {
            fn from(value: StoredEffect) -> Self {
                match value { $($( StoredEffect::$variant(stored::$variant { $($field),* }) =>
                    Self::$variant { $($field),* }, )+)+ }
            }
        }
        impl Effect {
            pub fn name(&self) -> &'static str {
                match self { $($(Self::$variant { .. } => $name,)+)+ }
            }
            pub fn category(&self) -> &'static str {
                match self { $( $(Self::$variant { .. })|+ => $category, )+ }
            }
            pub fn all_defaults() -> Vec<Self> {
                vec![$($( Self::$variant { $($field: $default),* }, )+)+]
            }
            pub fn apply(&self, img: RgbaImage) -> RgbaImage {
                if img.width() == 0 || img.height() == 0 { return img; }
                match self { $( $(Self::$variant { .. })|+ => $group::apply(self,img), )+ }
            }
            pub fn ui(&mut self, ui: &mut egui::Ui) -> bool {
                let mut changed = false;
                match self { $($( Self::$variant { $($field),* } => {
                    $(changed |= editor::$widget(ui, $field, $($arg),*);)*
                }, )+)+ }
                changed
            }
        }
    }
}
include!("catalog.rs");

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EffectPreset {
    pub name: String,
    pub effects: Vec<(bool, Effect)>,
}

pub fn default_presets() -> Vec<EffectPreset> {
    let shadow = Effect::Shadow {
        radius: 12,
        opacity: 0.55,
        offset: [0, 5],
        color: BLACK,
        auto_resize: true,
    };
    let preset = |name: &str, effects: Vec<Effect>| EffectPreset {
        name: name.into(),
        effects: effects.into_iter().map(|e| (true, e)).collect(),
    };
    vec![
        preset("Drop shadow", vec![shadow.clone()]),
        preset(
            "Rounded + shadow",
            vec![Effect::RoundedCorners { radius: 12 }, shadow.clone()],
        ),
        preset(
            "Polaroid",
            vec![
                Effect::Polaroid {},
                Effect::Canvas {
                    margins: [12, 12, 12, 40],
                    percent: false,
                    color: WHITE,
                },
                shadow,
            ],
        ),
        preset(
            "Torn edge",
            vec![Effect::TornEdge {
                depth: 10,
                range: 18,
                sides: [true; 4],
                curved: true,
            }],
        ),
        preset(
            "Watermark (text)",
            vec![Effect::Text {
                text: "Watermark".into(),
                style: TextStyle::default(),
            }],
        ),
    ]
}
pub fn apply_preset(img: RgbaImage, p: &EffectPreset) -> RgbaImage {
    p.effects
        .iter()
        .filter(|(on, _)| *on)
        .fold(img, |img, (_, effect)| effect.apply(img))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    pub font_path: String,
    pub font_size: f32,
    pub color: Color,
    pub placement: Placement,
    pub offset: [i32; 2],
    pub outline: u32,
    pub outline_color: Color,
    pub shadow: bool,
    pub shadow_offset: [i32; 2],
    pub shadow_color: Color,
    pub background: bool,
    pub background_color: Color,
    pub padding: u32,
    pub auto_hide: bool,
}
impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_path: String::new(),
            font_size: 16.,
            color: [235, 235, 235, 255],
            placement: Placement::BottomRight,
            offset: [5, 5],
            outline: 0,
            outline_color: BLACK,
            shadow: true,
            shadow_offset: [-1, -1],
            shadow_color: BLACK,
            background: true,
            background_color: [42, 47, 56, 255],
            padding: 5,
            auto_hide: false,
        }
    }
}

#[cfg(test)]
mod tests;
