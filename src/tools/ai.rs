use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use image::RgbaImage;
use serde_json::{json, Value};

pub fn analyze(img_png: &[u8], cfg: &ToolSettings) -> Res<String> {
    let provider = cfg.ai_provider.as_str();
    let model = cfg.ai_model.trim();
    let key = cfg.ai_api_key.trim();
    if model.is_empty() {
        return Err("Enter a vision model name".into());
    }
    let data = STANDARD.encode(img_png);
    let prompt = &cfg.ai_prompt;
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(err)?;
    let custom = cfg.ai_base_url.trim().trim_end_matches('/');
    let req = match provider {
        "OpenAI" | "OpenRouter" => {
            let base = match provider {
                "OpenRouter" => "https://openrouter.ai/api/v1",
                _ if custom.is_empty() => "https://api.openai.com/v1",
                _ => custom,
            };
            let mut request = client.post(format!("{base}/chat/completions"));
            if !key.is_empty() {
                request = request.bearer_auth(key);
            }
            request.json(&json!({
                "model": model,
                "messages": [{"role": "user", "content": [
                    {"type": "text", "text": prompt},
                    {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{data}")}}
                ]}]
            }))
        }
        "Gemini" => {
            let mut url =
                reqwest::Url::parse("https://generativelanguage.googleapis.com/v1beta/models/")
                    .map_err(err)?;
            let method = format!("{}:generateContent", model.trim_start_matches("models/"));
            url.path_segments_mut()
                .map_err(|_| "Invalid Gemini URL")?
                .pop_if_empty()
                .push(&method);
            client.post(url).header("x-goog-api-key", key).json(&json!({
                "contents": [{"parts": [
                    {"text": prompt},
                    {"inline_data": {"mime_type": "image/png", "data": data}}
                ]}]
            }))
        }
        "Ollama" => client.post("http://localhost:11434/api/chat").json(&json!({
            "model": model, "stream": false,
            "messages": [{"role": "user", "content": prompt, "images": [data]}]
        })),
        _ => return Err(format!("Unknown provider: {provider}")),
    };
    let response = req.send().map_err(err)?;
    let status = response.status();
    let body: Value = response
        .json()
        .map_err(|e| format!("{provider} ({status}): {e}"))?;
    if !status.is_success() {
        return Err(format!(
            "{provider} ({status}): {}",
            body.pointer("/error/message")
                .or(body.get("error"))
                .and_then(Value::as_str)
                .unwrap_or("Request failed")
        ));
    }
    let answer = match provider {
        "Gemini" => body
            .pointer("/candidates/0/content/parts")
            .and_then(Value::as_array)
            .map(|p| {
                p.iter()
                    .filter(|v| v["thought"] != true)
                    .filter_map(|v| v["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            }),
        "Ollama" => body
            .pointer("/message/content")
            .and_then(Value::as_str)
            .map(str::to_owned),
        _ => body
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .map(str::to_owned),
    };
    answer
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("{provider} returned no answer text"))
}
#[derive(Default)]
pub struct AiTool {
    image: Option<Arc<RgbaImage>>,
    path: String,
    answer: String,
    provider_settings: std::collections::HashMap<String, (String, String)>,
    job: Job<String>,
}
impl AiTool {
    pub fn with_image(img: RgbaImage) -> Self {
        Self {
            image: Some(Arc::new(img)),
            ..Self::default()
        }
    }
    pub fn ui(&mut self, ui: &mut egui::Ui, c: &mut ToolSettings) {
        ui.heading("Analyze image");
        if let Some(img) = &self.image {
            ui.label(format!(
                "Captured image · {} × {}",
                img.width(),
                img.height()
            ));
        }
        path_input(ui, "Image file", &mut self.path, Pick::File);
        ui.group(|ui| {
            let previous = c.ai_provider.clone();
            choice(
                ui,
                "Provider",
                &mut c.ai_provider,
                &["OpenAI", "OpenRouter", "Gemini", "Ollama"],
            );
            if previous != c.ai_provider {
                self.provider_settings.insert(
                    previous,
                    (
                        std::mem::take(&mut c.ai_model),
                        std::mem::take(&mut c.ai_api_key),
                    ),
                );
                (c.ai_model, c.ai_api_key) = self
                    .provider_settings
                    .remove(&c.ai_provider)
                    .unwrap_or_else(|| {
                        let model = match c.ai_provider.as_str() {
                            "OpenRouter" => "openai/gpt-4o-mini",
                            "Gemini" => "gemini-2.5-flash",
                            "Ollama" => "llava",
                            _ => "gpt-4o-mini",
                        };
                        (model.to_owned(), String::new())
                    });
            }
            if c.ai_provider == "OpenAI" {
                ui.label("Base URL (optional)");
                ui.text_edit_singleline(&mut c.ai_base_url);
            }
            if c.ai_provider != "Ollama" {
                ui.label("API key");
                ui.add(egui::TextEdit::singleline(&mut c.ai_api_key).password(true));
            }
            ui.label("Model");
            ui.text_edit_singleline(&mut c.ai_model);
        });
        ui.label("Prompt");
        ui.text_edit_multiline(&mut c.ai_prompt);
        if self.job.button(ui, "Analyze") {
            let cfg = c.clone();
            let path = self.path.trim().to_owned();
            let capture = self.image.clone();
            self.job.start(move |p| {
                p.set(0.1, "Preparing image");
                let img = if path.is_empty() {
                    capture.ok_or("Choose an image")?
                } else {
                    Arc::new(crate::codec::load_image(Path::new(&path))?)
                };
                let mut png = std::io::Cursor::new(Vec::new());
                img.write_to(&mut png, image::ImageFormat::Png)
                    .map_err(err)?;
                p.set(0.35, format!("Waiting for {}", cfg.ai_provider));
                analyze(png.get_ref(), &cfg)
            });
        }
        if let Some(s) = self.job.poll(ui) {
            self.answer = s;
        }
        if !self.answer.is_empty() {
            if ui.button("Copy answer").clicked() {
                ui.ctx().copy_text(self.answer.clone());
            }
            egui::ScrollArea::vertical().show(ui, |ui| ui.label(&self.answer));
        }
    }
}
