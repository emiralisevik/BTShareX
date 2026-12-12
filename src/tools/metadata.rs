use super::*;
use std::io::BufReader;

pub fn strip_metadata(path: impl AsRef<Path>) -> Res<PathBuf> {
    let path = path.as_ref();
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .ok_or("Missing image extension")?;
    let mut name = path.file_stem().ok_or("Missing file name")?.to_owned();
    name.push("-stripped.");
    name.push(ext);
    let output = path.with_file_name(name);
    if ext.eq_ignore_ascii_case("bti") {
        use std::io::Write;
        let img = crate::codec::load_image(path)?;
        new_output(&output, |f| {
            f.write_all(&crate::codec::bti::encode(&img)).map_err(err)
        })?;
    } else {
        let fmt = image::ImageFormat::from_extension(ext).ok_or("Unsupported output format")?;
        use image::ImageDecoder;
        let mut decoder = image::ImageReader::open(path)
            .map_err(err)?
            .with_guessed_format()
            .map_err(err)?
            .into_decoder()
            .map_err(err)?;
        let orientation = decoder.orientation().map_err(err)?;
        let mut img = image::DynamicImage::from_decoder(decoder).map_err(err)?;
        img.apply_orientation(orientation);
        new_output(&output, |f| img.write_to(f, fmt).map_err(err))?;
    }
    Ok(output)
}
fn inspect(path: &Path) -> Res<String> {
    let mut file = BufReader::new(File::open(path).map_err(err)?);
    let meta = file.get_ref().metadata().map_err(err)?;
    let mut out = format!("{}\n{} bytes\n", path.display(), meta.len());
    if let Ok(t) = meta.modified() {
        out.push_str(&format!(
            "Modified {}\n",
            chrono::DateTime::<chrono::Local>::from(t)
        ));
    }
    if let Ok((w, h)) = image::image_dimensions(path) {
        out.push_str(&format!("{w} × {h} pixels\n"));
    }
    match exif::Reader::new().read_from_container(&mut file) {
        Ok(exif) => {
            for field in exif.fields() {
                out.push_str(&format!(
                    "\n{} · {}    {}",
                    field.ifd_num,
                    field.tag,
                    field.display_value().with_unit(&exif)
                ));
            }
        }
        Err(e) => out.push_str(&format!("\nEXIF: {e}")),
    }
    Ok(out)
}
#[derive(Default)]
pub struct MetadataTool {
    path: String,
    job: Job<String>,
    result: String,
}
impl MetadataTool {
    pub fn ui(&mut self, ui: &mut egui::Ui, _: &mut ToolSettings) {
        ui.heading("Image metadata");
        path_input(ui, "Image file", &mut self.path, Pick::File);
        ui.small("Stripping saves a still image. Animated inputs use the first frame.");
        ui.horizontal(|ui| {
            if self.job.button(ui, "Read metadata") {
                let path = PathBuf::from(&self.path);
                self.job.start(move |_| inspect(&path));
            }
            if self.job.button(ui, "Strip metadata") {
                let path = self.path.clone();
                self.job.start(move |p| {
                    p.set(0.1, "Re-encoding image");
                    Ok(format!("Saved {}", strip_metadata(path)?.display()))
                });
            }
        });
        if let Some(s) = self.job.poll(ui) {
            self.result = s;
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.label(&self.result);
        });
    }
}
