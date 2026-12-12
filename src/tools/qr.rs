use super::*;
use image::{Rgba, RgbaImage};
pub fn qr_image(text: &str, size: u32) -> Res<RgbaImage> {
    let qr = qrcode::QrCode::new(text.as_bytes()).map_err(err)?;
    let modules = qr.width() as u32;
    let scale = size / (modules + 8);
    if scale == 0 || size > 4096 {
        return Err(format!("Choose a size from {} to 4096 pixels", modules + 8));
    }
    let offset = (size - modules * scale) / 2;
    let mut image = RgbaImage::from_pixel(size, size, Rgba([255; 4]));
    for y in 0..modules {
        for x in 0..modules {
            if qr[(x as usize, y as usize)] == qrcode::Color::Dark {
                for dy in 0..scale {
                    for dx in 0..scale {
                        image.put_pixel(
                            offset + x * scale + dx,
                            offset + y * scale + dy,
                            Rgba([0, 0, 0, 255]),
                        );
                    }
                }
            }
        }
    }
    Ok(image)
}
pub fn decode_qr(img: &RgbaImage) -> Vec<String> {
    let gray = image::DynamicImage::ImageRgba8(img.clone()).into_luma8();
    rqrr::PreparedImage::prepare(gray)
        .detect_grids()
        .into_iter()
        .filter_map(|grid| grid.decode().ok().map(|(_, s)| s))
        .collect()
}
#[derive(Default)]
pub struct QrTool {
    text: String,
    path: String,
    decoded: Vec<String>,
    did_decode: bool,
    preview: Option<(String, u32, egui::TextureHandle)>,
    job: Job<Vec<String>>,
    save: Job<String>,
    status: String,
}
impl QrTool {
    pub fn with_text(text: String) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }
    pub fn with_image(img: RgbaImage) -> Self {
        Self {
            decoded: decode_qr(&img),
            did_decode: true,
            ..Self::default()
        }
    }
    pub fn ui(&mut self, ui: &mut egui::Ui, c: &mut ToolSettings) {
        ui.heading("QR code");
        ui.label("Text to encode");
        ui.text_edit_multiline(&mut self.text);
        ui.add(egui::Slider::new(&mut c.qr_size, 64..=2048).text("PNG size"));
        if !self.text.is_empty() {
            if self
                .preview
                .as_ref()
                .is_none_or(|(s, n, _)| s != &self.text || *n != c.qr_size)
            {
                // Use a compact module-aligned texture. Full-resolution PNG encoding runs on the worker.
                match qrcode::QrCode::new(self.text.as_bytes())
                    .map_err(err)
                    .and_then(|code| {
                        let side = (code.width() as u32 + 8) * 2;
                        if c.qr_size < side / 2 {
                            return Err("Increase PNG size for this text".into());
                        }
                        qr_image(&self.text, side)
                    }) {
                    Ok(img) => {
                        let color = egui::ColorImage::from_rgba_unmultiplied(
                            [img.width() as usize, img.height() as usize],
                            img.as_raw(),
                        );
                        self.preview = Some((
                            self.text.clone(),
                            c.qr_size,
                            ui.ctx()
                                .load_texture("QR code", color, egui::TextureOptions::NEAREST),
                        ));
                    }
                    Err(e) => {
                        self.preview = None;
                        ui.colored_label(ui.visuals().error_fg_color, e);
                    }
                }
            }
            if let Some((_, _, tex)) = &self.preview {
                let side = (c.qr_size as f32).min(300.).min(ui.available_width());
                ui.image((tex.id(), egui::vec2(side, side)));
                ui.horizontal(|ui| {
                    if ui.button("Copy text").clicked() {
                        ui.ctx().copy_text(self.text.clone());
                    }
                    if self.save.button(ui, "Save PNG…") {
                        if let Some(path) =
                            rfd::FileDialog::new().set_file_name("qr.png").save_file()
                        {
                            let text = self.text.clone();
                            let size = c.qr_size;
                            self.save.start(move |_| {
                                save_png(&qr_image(&text, size)?, &path)?;
                                Ok(format!("Saved {}", path.display()))
                            });
                        }
                    }
                });
            }
        }
        if let Some(s) = self.save.poll(ui) {
            self.status = s;
        }
        ui.label(&self.status);
        ui.separator();
        path_input(ui, "Image to decode", &mut self.path, Pick::File);
        if self.job.button(ui, "Decode image") {
            let path = PathBuf::from(&self.path);
            self.job.start(move |p| {
                p.set(0.1, "Reading QR codes");
                Ok(decode_qr(&crate::codec::load_image(&path)?))
            });
        }
        if let Some(v) = self.job.poll(ui) {
            self.decoded = v;
            self.did_decode = true;
        }
        if self.did_decode && self.decoded.is_empty() {
            ui.label("No readable QR code found");
        }
        for (i, s) in self.decoded.iter().enumerate() {
            ui.label(s);
            if ui
                .push_id(i, |ui| ui.button("Copy decoded text"))
                .inner
                .clicked()
            {
                ui.ctx().copy_text(s.clone());
            }
        }
    }
}
