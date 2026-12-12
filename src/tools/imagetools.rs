use super::*;
use image::{imageops, ImageEncoder, Rgba, RgbaImage};
use std::io::Write;

fn canvas_size(images: &[RgbaImage], vertical: bool, spacing: u32) -> Option<(u32, u32)> {
    let mut along = u32::try_from(images.len().checked_sub(1)?)
        .ok()?
        .checked_mul(spacing)?;
    let mut across = 0;
    for img in images {
        let (w, h) = img.dimensions();
        let (a, b) = if vertical { (h, w) } else { (w, h) };
        along = along.checked_add(a)?;
        across = across.max(b);
    }
    if u64::from(along) * u64::from(across) > 128 * 1024 * 1024 {
        return None;
    }
    Some(if vertical {
        (across, along)
    } else {
        (along, across)
    })
}
/// Empty input or an unrepresentable canvas returns a zero-sized image.
pub fn combine(
    images: &[RgbaImage],
    vertical: bool,
    spacing: u32,
    align: u8,
    bg: [u8; 4],
) -> RgbaImage {
    let Some((w, h)) = canvas_size(images, vertical, spacing) else {
        return RgbaImage::new(0, 0);
    };
    let mut out = RgbaImage::from_pixel(w, h, Rgba(bg));
    let mut pos = 0i64;
    for img in images {
        let gap = if vertical {
            w - img.width()
        } else {
            h - img.height()
        };
        let offset = i64::from(match align {
            1 => gap / 2,
            2 => gap,
            _ => 0,
        });
        let (x, y) = if vertical {
            (offset, pos)
        } else {
            (pos, offset)
        };
        imageops::overlay(&mut out, img, x, y);
        pos += i64::from(if vertical { img.height() } else { img.width() }) + i64::from(spacing);
    }
    out
}
fn boundary(i: u32, extent: u32, count: u32) -> u32 {
    (u64::from(i) * u64::from(extent) / u64::from(count)) as u32
}
fn grid_tile(img: &RgbaImage, r: u32, c: u32, rows: u32, cols: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    let x = boundary(c, w, cols);
    let y = boundary(r, h, rows);
    imageops::crop_imm(
        img,
        x,
        y,
        boundary(c + 1, w, cols) - x,
        boundary(r + 1, h, rows) - y,
    )
    .to_image()
}
/// Row-major tiles cover every source pixel, including uneven right and bottom edges.
pub fn split(img: &RgbaImage, rows: u32, cols: u32) -> Vec<RgbaImage> {
    let rows = rows.min(img.height());
    let cols = cols.min(img.width());
    (0..rows)
        .flat_map(|r| (0..cols).map(move |c| grid_tile(img, r, c, rows, cols)))
        .collect()
}
#[derive(Default)]
struct Output {
    path: String,
    job: Job<String>,
    result: String,
}
impl Output {
    fn dest(&self) -> Res<PathBuf> {
        if self.path.trim().is_empty() {
            Err("Choose an output path".into())
        } else {
            Ok(PathBuf::from(self.path.trim()))
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, kind: Pick) {
        path_input(
            ui,
            if kind == Pick::Save {
                "Output PNG"
            } else {
                "Output folder"
            },
            &mut self.path,
            kind,
        );
    }
    fn poll(&mut self, ui: &mut egui::Ui) {
        if let Some(s) = self.job.poll(ui) {
            self.result = s;
        }
        egui::ScrollArea::vertical()
            .id_salt("report")
            .max_height(200.)
            .show(ui, |ui| ui.label(&self.result));
    }
}
#[derive(Default)]
pub struct CombinerTool {
    files: Files,
    out: Output,
}
impl CombinerTool {
    pub fn ui(&mut self, ui: &mut egui::Ui, c: &mut ToolSettings) {
        ui.heading("Combine images");
        self.files.ui(ui);
        ui.group(|ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut c.combiner_vertical, true, "Vertical");
                ui.selectable_value(&mut c.combiner_vertical, false, "Horizontal");
            });
            ui.horizontal(|ui| {
                ui.label("Align");
                for (i, s) in ["Start", "Center", "End"].iter().enumerate() {
                    ui.selectable_value(&mut c.combiner_align, i as u8, *s);
                }
            });
            ui.add(
                egui::DragValue::new(&mut c.combiner_spacing)
                    .range(0..=8192)
                    .suffix(" px spacing"),
            );
            ui.horizontal(|ui| {
                ui.label("Background");
                ui.color_edit_button_srgba_unmultiplied(&mut c.combiner_background);
            });
        });
        self.out.ui(ui, Pick::Save);
        if self.out.job.button(ui, "Combine") {
            let files = self.files.paths();
            let dest = self.out.dest();
            let (v, s, a, b) = (
                c.combiner_vertical,
                c.combiner_spacing,
                c.combiner_align,
                c.combiner_background,
            );
            self.out.job.start(move |p| {
                let dest = dest?;
                if files.is_empty() {
                    return Err("Choose images to combine".into());
                }
                let mut imgs = vec![];
                for (i, path) in files.iter().enumerate() {
                    p.set(
                        i as f32 / (files.len() + 1) as f32,
                        format!("Loading {}", path.display()),
                    );
                    imgs.push(crate::codec::load_image(path)?);
                }
                p.set(0.9, "Composing PNG");
                let img = combine(&imgs, v, s, a, b);
                if img.width() == 0 || img.height() == 0 {
                    return Err("Combined canvas is empty or too large".into());
                }
                save_png(&img, &dest)?;
                Ok(format!("Saved {}", dest.display()))
            });
        }
        self.out.poll(ui);
    }
}
#[derive(Default)]
pub struct SplitterTool {
    path: String,
    fixed: bool,
    tile: [u32; 2],
    out: Output,
}
impl SplitterTool {
    pub fn ui(&mut self, ui: &mut egui::Ui, c: &mut ToolSettings) {
        ui.heading("Split image");
        path_input(ui, "Image file", &mut self.path, Pick::File);
        ui.group(|ui| {
            ui.checkbox(&mut self.fixed, "Use fixed tile size");
            if self.fixed {
                if self.tile == [0, 0] {
                    self.tile = [256, 256];
                }
                dimensions(ui, &mut self.tile[0], "Tile width");
                dimensions(ui, &mut self.tile[1], "Tile height");
            } else {
                dimensions(ui, &mut c.splitter_rows, "Rows");
                dimensions(ui, &mut c.splitter_cols, "Columns");
            }
        });
        self.out.ui(ui, Pick::Folder);
        if self.out.job.button(ui, "Save tiles") {
            let (rows, cols) = (c.splitter_rows, c.splitter_cols);
            let tile = self.tile;
            let fixed = self.fixed;
            let path = PathBuf::from(&self.path);
            let dest = self.out.dest();
            self.out.job.start(move |p| {
                let dest = dest?;
                let img = crate::codec::load_image(&path)?;
                std::fs::create_dir_all(&dest).map_err(err)?;
                let (w, h) = img.dimensions();
                let (rows, cols) = if fixed {
                    (h.div_ceil(tile[1].max(1)), w.div_ceil(tile[0].max(1)))
                } else {
                    (rows.clamp(1, h.max(1)), cols.clamp(1, w.max(1)))
                };
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                let total = u64::from(rows) * u64::from(cols);
                for r in 0..rows {
                    for c in 0..cols {
                        let n = u64::from(r) * u64::from(cols) + u64::from(c);
                        p.set(
                            n as f32 / total as f32,
                            format!("Tile {} of {total}", n + 1),
                        );
                        let piece = if fixed {
                            let x = c * tile[0];
                            let y = r * tile[1];
                            imageops::crop_imm(&img, x, y, tile[0].min(w - x), tile[1].min(h - y))
                                .to_image()
                        } else {
                            grid_tile(&img, r, c, rows, cols)
                        };
                        save_png(
                            &piece,
                            &dest.join(format!("{stem}-{}-{}.png", r + 1, c + 1)),
                        )?;
                    }
                }
                Ok(format!("Saved {total} tiles in {}", dest.display()))
            });
        }
        self.out.poll(ui);
    }
}
fn dimensions(ui: &mut egui::Ui, value: &mut u32, label: &str) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(egui::DragValue::new(value).range(1..=32768));
    });
}

fn batch(
    files: Vec<PathBuf>,
    dest: Res<PathBuf>,
    p: Progress,
    suffix: &str,
    write: impl Fn(&RgbaImage, &Path) -> Res<()>,
) -> Res<String> {
    use std::fmt::Write as _;
    let dest = dest?;
    if files.is_empty() {
        return Err("Choose input images".into());
    }
    std::fs::create_dir_all(&dest).map_err(err)?;
    let mut report = String::new();
    for (i, path) in files.iter().enumerate() {
        p.set(
            i as f32 / files.len() as f32,
            format!("{} of {} · {}", i + 1, files.len(), path.display()),
        );
        let mut name = path.file_stem().unwrap_or_default().to_owned();
        name.push(suffix);
        let target = dest.join(name);
        let result = (|| {
            let before = path.metadata().map_err(err)?.len();
            let img = crate::codec::load_image(path)?;
            write(&img, &target)?;
            let after = target.metadata().map_err(err)?.len();
            Ok::<_, String>((before, after))
        })();
        match result {
            Ok((b, a)) => {
                let _ = writeln!(report, "{} · {b} → {a} bytes", target.display());
            }
            Err(e) => {
                let _ = writeln!(report, "{} · {e}", path.display());
            }
        }
    }
    Ok(report)
}
#[derive(Default)]
pub struct ThumbnailerTool {
    files: Files,
    out: Output,
}
impl ThumbnailerTool {
    pub fn ui(&mut self, ui: &mut egui::Ui, c: &mut ToolSettings) {
        ui.heading("Image thumbnails");
        self.files.ui(ui);
        ui.group(|ui| {
            dimensions(ui, &mut c.thumbnailer_width, "Maximum width");
            dimensions(ui, &mut c.thumbnailer_height, "Maximum height");
        });
        self.out.ui(ui, Pick::Folder);
        if self.out.job.button(ui, "Create thumbnails") {
            let files = self.files.paths();
            let dest = self.out.dest();
            let (w, h) = (c.thumbnailer_width, c.thumbnailer_height);
            self.out.job.start(move |p| {
                batch(files, dest, p, "-thumb.png", |img, path| {
                    let thumb = image::DynamicImage::ImageRgba8(img.clone())
                        .thumbnail(w.max(1).min(img.width()), h.max(1).min(img.height()));
                    save_png(&thumb.into_rgba8(), path)
                })
            });
        }
        self.out.poll(ui);
    }
}

fn encode(img: &RgbaImage, path: &Path, format: &str, quality: u8) -> Res<()> {
    use image::codecs::{
        jpeg::JpegEncoder,
        png::{CompressionType, FilterType, PngEncoder},
        webp::WebPEncoder,
    };
    let (w, h) = img.dimensions();
    let color = image::ExtendedColorType::Rgba8;
    new_output(path, |f| match format {
        "png" => PngEncoder::new_with_quality(f, CompressionType::Best, FilterType::Adaptive)
            .write_image(img, w, h, color)
            .map_err(err),
        "jpeg" => JpegEncoder::new_with_quality(f, quality)
            .encode_image(&image::DynamicImage::ImageRgba8(img.clone()).into_rgb8())
            .map_err(err),
        "webp" => WebPEncoder::new_lossless(f)
            .write_image(img, w, h, color)
            .map_err(err),
        "bmp" | "tiff" => img
            .write_to(
                f,
                if format == "bmp" {
                    image::ImageFormat::Bmp
                } else {
                    image::ImageFormat::Tiff
                },
            )
            .map_err(err),
        "bti" => f.write_all(&crate::codec::bti::encode(img)).map_err(err),
        _ => Err("Unknown image format".into()),
    })
}
pub struct ConverterTool {
    files: Files,
    out: Output,
    format: String,
    quality: u8,
}
impl Default for ConverterTool {
    fn default() -> Self {
        Self {
            files: Files::default(),
            out: Output::default(),
            format: "png".into(),
            quality: 90,
        }
    }
}
impl ConverterTool {
    pub fn ui(&mut self, ui: &mut egui::Ui, _: &mut ToolSettings) {
        ui.heading("Convert images");
        self.files.ui(ui);
        ui.group(|ui| {
            choice(
                ui,
                "Output format",
                &mut self.format,
                &["png", "jpeg", "webp", "bmp", "tiff", "bti"],
            );
            if self.format == "jpeg" {
                ui.add(egui::Slider::new(&mut self.quality, 1..=100).text("JPEG quality"));
            }
        });
        self.out.ui(ui, Pick::Folder);
        if self.out.job.button(ui, "Convert") {
            let files = self.files.paths();
            let dest = self.out.dest();
            let format = self.format.clone();
            let quality = self.quality;
            self.out.job.start(move |p| {
                batch(files, dest, p, &format!(".{format}"), |img, path| {
                    encode(img, path, &format, quality)
                })
            });
        }
        self.out.poll(ui);
    }
}
