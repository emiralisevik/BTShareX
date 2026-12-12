use super::*;
use sha2::Digest;
use std::io::Read;

const ALGOS: [&str; 6] = ["CRC32", "MD5", "SHA-1", "SHA-256", "SHA-384", "SHA-512"];
pub fn hash_file(path: impl AsRef<Path>, algo: &str) -> Res<String> {
    compute(path.as_ref(), algo, |_| {})
}
fn compute(path: &Path, algo: &str, mut progress: impl FnMut(f32)) -> Res<String> {
    let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let size = file.metadata().map_err(err)?.len();
    let mut crc = crc32fast::Hasher::new();
    let mut digest: Option<Box<dyn sha2::digest::DynDigest>> =
        match algo.to_ascii_uppercase().replace('-', "").as_str() {
            "CRC32" => None,
            "MD5" => Some(Box::new(md5::Md5::new())),
            "SHA1" => Some(Box::new(sha1::Sha1::new())),
            "SHA256" => Some(Box::new(sha2::Sha256::new())),
            "SHA384" => Some(Box::new(sha2::Sha384::new())),
            "SHA512" => Some(Box::new(sha2::Sha512::new())),
            _ => return Err(format!("Unknown algorithm: {algo}")),
        };
    let mut buf = vec![0; 128 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf).map_err(err)?;
        if n == 0 {
            break;
        }
        if let Some(h) = digest.as_mut() {
            h.update(&buf[..n]);
        } else {
            crc.update(&buf[..n]);
        }
        total += n as u64;
        progress(total as f32 / size.max(1) as f32);
    }
    Ok(match digest {
        Some(h) => hex::encode(h.finalize()),
        None => format!("{:08x}", crc.finalize()),
    })
}
#[derive(Default)]
pub struct HashCheckTool {
    files: Files,
    algo: String,
    expected: String,
    result_algo: String,
    job: Job<Vec<(PathBuf, String)>>,
    results: Vec<(PathBuf, String)>,
}
impl HashCheckTool {
    pub fn ui(&mut self, ui: &mut egui::Ui, _: &mut ToolSettings) {
        ui.heading("Hash check");
        self.files.ui(ui);
        if self.algo.is_empty() {
            self.algo = "SHA-256".into();
        }
        choice(ui, "Algorithm", &mut self.algo, &ALGOS);
        ui.label("Expected hash");
        ui.text_edit_singleline(&mut self.expected);
        if self.job.button(ui, "Compute hashes") {
            self.results.clear();
            self.result_algo.clone_from(&self.algo);
            let paths = self.files.paths();
            let algo = self.algo.clone();
            self.job.start(move |p| {
                if paths.is_empty() {
                    return Err("Choose a file".into());
                }
                let mut out = vec![];
                for (i, path) in paths.iter().enumerate() {
                    let label = format!("{algo} · {}", path.display());
                    let s = compute(path, &algo, |f| {
                        p.set((i as f32 + f) / paths.len() as f32, &label)
                    })?;
                    out.push((path.clone(), s));
                }
                Ok(out)
            });
        }
        if let Some(r) = self.job.poll(ui) {
            self.results = r;
        }
        if !self.results.is_empty() {
            ui.strong(format!("{} results", self.result_algo));
        }
        if self.results.len() == 2 {
            ui.strong(if self.results[0].1 == self.results[1].1 {
                "File hashes match"
            } else {
                "File hashes differ"
            });
        }
        for (path, s) in &self.results {
            ui.label(path.display().to_string());
            if !self.expected.trim().is_empty() {
                let matched = s.eq_ignore_ascii_case(self.expected.trim());
                ui.colored_label(
                    if matched {
                        egui::Color32::LIGHT_GREEN
                    } else {
                        ui.visuals().error_fg_color
                    },
                    if matched {
                        "Matches expected hash"
                    } else {
                        "Different from expected hash"
                    },
                );
            }
            ui.monospace(s);
            if ui
                .push_id(path, |ui| ui.small_button("Copy"))
                .inner
                .clicked()
            {
                ui.ctx().copy_text(s.clone());
            }
        }
    }
}
