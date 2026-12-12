use super::*;
use image::Rgba;
use serde_json::{json, Value};

fn fixture() -> RgbaImage {
    RgbaImage::from_fn(64, 48, |x, y| {
        Rgba([
            (3 * x) as u8,
            (5 * y) as u8,
            (x ^ y) as u8,
            if x < 4 || y < 4 { 0 } else { 255 },
        ])
    })
}
#[test]
fn catalog_renders_and_round_trips() -> Result<(), Box<dyn std::error::Error>> {
    let source = fixture();
    let effects = Effect::all_defaults();
    assert_eq!(effects.len(), 51);
    let mut names = std::collections::HashSet::new();
    for e in effects {
        assert!(names.insert(e.name()));
        let full = serde_json::to_value(&e)?;
        let decoded: Effect = serde_json::from_value(full.clone())?;
        assert_eq!(serde_json::to_value(decoded)?, full);
        let minimal: Effect = serde_json::from_value(json!({"type":full["type"]}))?;
        assert_eq!(serde_json::to_value(&minimal)?, full, "{}", e.name());
        let img = minimal.apply(source.clone());
        assert!(img.width() > 0 && img.height() > 0, "{}", e.name());
        assert_eq!(e.apply(RgbaImage::new(0, 7)).dimensions(), (0, 7));
    }
    for p in default_presets() {
        let wire = serde_json::to_string(&p)?;
        let restored: EffectPreset = serde_json::from_str(&wire)?;
        assert_eq!(serde_json::to_value(p)?, serde_json::to_value(restored)?);
    }
    Ok(())
}
#[test]
fn omitted_and_custom_parameters_survive_import() -> Result<(), Box<dyn std::error::Error>> {
    let p: EffectPreset = serde_json::from_value(
        json!({"name":"Example","effects":[[true,{"type":"Shadow","radius":2}],[false,{"type":"Inverse"}]]}),
    )?;
    assert_eq!(apply_preset(fixture(), &p).dimensions(), (68, 52));
    let o: BeautifierOptions =
        serde_json::from_value(json!({"padding":4,"shadow_offset":[-12,7],"window_frame":true}))?;
    let restored: BeautifierOptions = serde_json::from_str(&serde_json::to_string(&o)?)?;
    assert_eq!(serde_json::to_value(o)?, serde_json::to_value(restored)?);
    Ok(())
}
#[test]
fn box_matches_clamped_reference_across_bands() {
    let (w, h) = (13u32, 141u32);
    let src = RgbaImage::from_fn(w, h, |x, y| Rgba([(x * y % 256) as u8, 0, 0, 255]));
    for r in [1i32, 19] {
        let got = Effect::Blur { radius: r as u32 }.apply(src.clone());
        let n = (r * 2 + 1) as u32;
        let horizontal = |x: i32, y: i32| {
            let sum: u32 = (-r..=r)
                .map(|dx| {
                    u32::from(
                        src.get_pixel(
                            (x + dx).clamp(0, w as i32 - 1) as u32,
                            y.clamp(0, h as i32 - 1) as u32,
                        )[0],
                    )
                })
                .sum();
            (sum + n / 2) / n
        };
        for (x, y) in [(0, 0), (6, 64), (9, 127), (12, 140)] {
            let sum: u32 = (-r..=r).map(|dy| horizontal(x, y + dy)).sum();
            assert_eq!(
                got.get_pixel(x as u32, y as u32)[0],
                ((sum + n / 2) / n) as u8
            );
        }
    }
}
#[test]
fn alpha_blur_and_custom_kernel() {
    let mut img = RgbaImage::from_pixel(15, 9, Rgba([255, 0, 0, 0]));
    img.put_pixel(7, 4, Rgba([0, 255, 0, 255]));
    let result = Effect::GaussianBlur { radius: 3 }.apply(img.clone());
    assert!(result.get_pixel(8, 4)[3] > 0);
    for p in result.pixels().filter(|p| p[3] > 0) {
        assert_eq!(&p.0[..3], &[0, 255, 0]);
    }
    let mut kernel = vec![0.; 25];
    kernel[12] = 2.;
    assert_eq!(
        Effect::MatrixConvolution {
            kernel,
            factor: 2.,
            offset: 0.
        }
        .apply(img.clone()),
        img
    );
}
#[test]
fn compositing_shadow_and_preset_order() {
    let base = RgbaImage::from_pixel(1, 1, Rgba([255, 0, 0, 128]));
    let p = EffectPreset {
        name: String::new(),
        effects: vec![
            (false, Effect::Inverse {}),
            (
                true,
                Effect::Background {
                    color: [0, 0, 255, 255],
                    use_gradient: false,
                    gradient: Gradient::default(),
                },
            ),
            (
                true,
                Effect::Shadow {
                    radius: 0,
                    offset: [-1, 1],
                    opacity: 0.5,
                    color: BLACK,
                    auto_resize: true,
                },
            ),
        ],
    };
    let img = apply_preset(base, &p);
    assert_eq!(img.dimensions(), (2, 2));
    assert_eq!(img.get_pixel(1, 0).0, [128, 0, 127, 255]);
    assert_eq!(img.get_pixel(0, 1).0, [0, 0, 0, 128]);
}
#[test]
fn transforms_preserve_center_and_crop() {
    let img = fixture();
    let rotated = Effect::Rotate {
        angle: 90.,
        auto_resize: true,
        color: CLEAR,
    }
    .apply(img.clone());
    assert_eq!(rotated.dimensions(), (48, 64));
    assert_eq!(rotated.get_pixel(47 - 14, 22), img.get_pixel(22, 14));
    let mut tile = RgbaImage::from_pixel(8, 8, Rgba(WHITE));
    tile.put_pixel(4, 4, Rgba(BLACK));
    let trimmed = Effect::AutoCrop {
        sides: [true; 4],
        padding: 1,
        tolerance: 0,
    }
    .apply(tile);
    assert_eq!(trimmed.dimensions(), (3, 3));
    assert_eq!(trimmed.get_pixel(1, 1).0, BLACK);
    let huge = Effect::Resize {
        width: u32::MAX,
        height: 0,
        mode: ResizeMode::Fit,
        when: ResizeWhen::Always,
    };
    assert_eq!(huge.apply(img.clone()), img);
}
#[test]
fn gradient_stops_smart_padding_and_chrome() {
    let mut img = RgbaImage::from_pixel(20, 20, Rgba(WHITE));
    img.put_pixel(10, 10, Rgba(BLACK));
    let mut o = BeautifierOptions {
        margin: 2,
        padding: 3,
        smart_padding: true,
        shadow_opacity: 0.,
        radius: 0,
        gradient: Gradient {
            angle: 0.,
            stops: vec![
                GradientStop {
                    position: 1.,
                    color: [0, 0, 255, 255],
                },
                GradientStop {
                    position: 0.,
                    color: [255, 0, 0, 255],
                },
                GradientStop {
                    position: 0.5,
                    color: [0, 255, 0, 255],
                },
            ],
        },
        ..Default::default()
    };
    let result = beautify(&img, &o);
    assert_eq!(result.dimensions(), (11, 11));
    assert_eq!(result.get_pixel(5, 5).0, BLACK);
    assert_eq!(result.get_pixel(2, 2).0, WHITE);
    assert_eq!(result.get_pixel(0, 0).0, [255, 0, 0, 255]);
    assert_eq!(result.get_pixel(5, 0).0, [0, 255, 0, 255]);
    assert_eq!(result.get_pixel(10, 0).0, [0, 0, 255, 255]);
    o.window_frame = true;
    o.smart_padding = false;
    o.aspect_ratio = AspectRatio::Square;
    o.background = Backdrop::Transparent;
    let framed = beautify(&img, &o);
    assert_eq!(framed.dimensions(), (62, 62));
    assert_eq!(framed.get_pixel(0, 0)[3], 0);
    assert_eq!(framed.get_pixel(36, 20).0, [255, 95, 87, 255]);
}
#[test]
fn editor_draws_all_controls() {
    let ctx = egui::Context::default();
    let mut presets = default_presets();
    let mut selected = 0;
    let mut opts = BeautifierOptions::default();
    let _ = ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            for mut effect in Effect::all_defaults() {
                ui.push_id(effect.name(), |ui| {
                    effect.ui(ui);
                });
            }
            presets_ui(ui, &mut presets, &mut selected);
            beautifier_ui(ui, &mut opts);
        });
    });
}

#[cfg(windows)]
#[test]
fn text_rasterizes_and_honors_placement() -> Result<(), Box<dyn std::error::Error>> {
    let v: Value = json!({"type":"Text","text":"Ab\n12","style":{"placement":"TopLeft","offset":[8,4],"padding":0,"background":false,"shadow":false}});
    let e: Effect = serde_json::from_value(v)?;
    let result = e.apply(RgbaImage::new(96, 64));
    assert!(result.pixels().any(|p| p[3] > 0 && p[3] < 255));
    assert!(result
        .enumerate_pixels()
        .filter(|(_, _, p)| p[3] > 0)
        .all(|(x, y, _)| x >= 8 && y >= 4));
    Ok(())
}
