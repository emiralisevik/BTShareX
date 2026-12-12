use super::syntax::{Encoding, Env};
use super::*;
use eframe::egui;
use reqwest::blocking::multipart::Form;
use std::collections::BTreeMap;
pub type Fields = BTreeMap<String, String>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct CustomUploader {
    pub version: String,
    pub name: String,
    pub destination_type: String,
    pub request_method: String,
    #[serde(rename = "RequestURL")]
    pub request_url: String,
    pub parameters: Fields,
    pub headers: Fields,
    pub body: String,
    pub arguments: Fields,
    pub file_form_name: String,
    pub data: String,
    #[serde(rename = "URL")]
    pub url: String,
    #[serde(rename = "ThumbnailURL")]
    pub thumbnail_url: String,
    #[serde(rename = "DeletionURL")]
    pub deletion_url: String,
    pub error_message: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}
impl Default for CustomUploader {
    fn default() -> Self {
        Self {
            version: "20.0.4".into(),
            name: String::new(),
            destination_type: String::new(),
            request_method: "POST".into(),
            request_url: String::new(),
            parameters: Fields::new(),
            headers: Fields::new(),
            body: "None".into(),
            arguments: Fields::new(),
            file_form_name: String::new(),
            data: String::new(),
            url: String::new(),
            thumbnail_url: String::new(),
            deletion_url: String::new(),
            error_message: String::new(),
            extra: Default::default(),
        }
    }
}
impl CustomUploader {
    pub(super) fn supports(&self, kind: DestKind) -> bool {
        let tag = match kind {
            DestKind::Image => "ImageUploader",
            DestKind::File => "FileUploader",
            DestKind::Text => "TextUploader",
            DestKind::UrlShortener => "URLShortener",
            DestKind::UrlSharing => "URLSharingService",
        };
        self.destination_type
            .split(',')
            .any(|s| s.trim().eq_ignore_ascii_case(tag))
    }
}
fn parse_sxcu(text: &str) -> R<CustomUploader> {
    let mut object: serde_json::Value =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(err)?;
    if let Some(fields) = object.as_object_mut() {
        fields.retain(|_, v| !v.is_null())
    }
    let mut u: CustomUploader = serde_json::from_value(object).map_err(err)?;
    required(&u.request_url, "custom uploader request URL")?;
    if u.name.trim().is_empty() {
        u.name = reqwest::Url::parse(&u.request_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_else(|| u.request_url.clone())
    }
    Ok(u)
}
pub fn import_sxcu(path: &Path) -> R<CustomUploader> {
    parse_sxcu(&std::fs::read_to_string(path).map_err(err)?)
}
pub fn export_sxcu(u: &CustomUploader, path: &Path) -> R<()> {
    std::fs::write(path, serde_json::to_vec_pretty(u).map_err(err)?).map_err(err)
}
const FILES: &str = "ImageUploader, TextUploader, FileUploader";
fn preset(
    name: &str,
    kind: &str,
    url: &str,
    body: &str,
    key: &str,
    result: &str,
) -> CustomUploader {
    CustomUploader {
        name: name.into(),
        destination_type: kind.into(),
        request_url: url.into(),
        body: body.into(),
        file_form_name: key.into(),
        url: result.into(),
        ..Default::default()
    }
}
pub fn builtin_presets() -> Vec<CustomUploader> {
    let mut cat = preset(
        "Catbox",
        FILES,
        "https://catbox.moe/user/api.php",
        "MultipartFormData",
        "fileToUpload",
        "{response}",
    );
    cat.arguments.insert("reqtype".into(), "fileupload".into());
    let mut list = vec![cat];
    for time in ["1h", "12h", "24h", "72h"] {
        let mut u = preset(
            &format!("Litterbox ({time})"),
            FILES,
            "https://litterbox.catbox.moe/resources/internals/api.php",
            "MultipartFormData",
            "fileToUpload",
            "{response}",
        );
        u.arguments = Fields::from([
            ("reqtype".into(), "fileupload".into()),
            ("time".into(), time.into()),
        ]);
        list.push(u);
    }
    list.extend([
        preset(
            "Uguu",
            FILES,
            "https://uguu.se/upload",
            "MultipartFormData",
            "files[]",
            "{json:files[0].url}",
        ),
        preset(
            "0x0.st",
            FILES,
            "https://0x0.st",
            "MultipartFormData",
            "file",
            "{response}",
        ),
        preset(
            "tmpfiles.org",
            FILES,
            "https://tmpfiles.org/api/v1/upload",
            "MultipartFormData",
            "file",
            "{json:data.url}",
        ),
        preset(
            "paste.rs",
            "TextUploader",
            "https://paste.rs",
            "Binary",
            "",
            "{response}",
        ),
    ]);
    let mut haste = preset(
        "Hastebin (toptal)",
        "TextUploader",
        "https://hastebin.com/documents",
        "Binary",
        "",
        "https://hastebin.com/share/{json:key}",
    );
    haste
        .headers
        .insert("Authorization".into(), "Bearer YOUR_HASTEBIN_TOKEN".into());
    list.push(haste);
    for (name, endpoint) in [
        ("is.gd", "https://is.gd/create.php"),
        ("v.gd", "https://v.gd/create.php"),
        ("TinyURL", "https://tinyurl.com/api-create.php"),
    ] {
        let mut u = preset(name, "URLShortener", endpoint, "None", "", "{response}");
        u.request_method = "GET".into();
        u.parameters.insert("url".into(), "{input}".into());
        if name != "TinyURL" {
            u.parameters.insert("format".into(), "simple".into());
        }
        list.push(u);
    }
    list
}
fn render_fields(fields: &Fields, env: Env) -> R<Fields> {
    fields
        .iter()
        .map(|(k, v)| Ok((env.render(k)?, env.render(v)?)))
        .collect()
}
pub(super) fn run(
    u: &CustomUploader,
    source: Source,
    name: &str,
    net: &Net,
    sharing: bool,
) -> R<UploadResult> {
    let env = Env {
        filename: name,
        input: match source {
            Source::Text(s) => s,
            _ => "",
        },
        ..Default::default()
    };
    let raw_url = Env {
        encoding: Encoding::Url,
        ..env
    }
    .render(&u.request_url)?;
    let method =
        reqwest::Method::from_bytes(env.render(&u.request_method)?.as_bytes()).map_err(err)?;
    let url = if raw_url.contains("://") {
        raw_url
    } else {
        format!("https://{raw_url}")
    };
    let mut req = net
        .client
        .request(method, url)
        .query(&render_fields(&u.parameters, env)?);
    let headers = render_fields(&u.headers, env)?;
    for (key, value) in &headers {
        req = req.header(key.as_str(), value.as_str())
    }
    let form_name = env.render(&u.file_form_name)?;
    let body = u.body.to_ascii_lowercase();
    req = match body.as_str() {
        "none" | "" => req,
        "multipartformdata" => {
            let mut form = Form::new();
            for (k, v) in render_fields(&u.arguments, env)? {
                form = form.text(k, v)
            }
            if !form_name.is_empty() {
                form = form.part(form_name, net.part(source, name)?);
            }
            req.multipart(form)
        }
        "formurlencoded" => req.form(&render_fields(&u.arguments, env)?),
        "json" | "xml" => {
            let json = body == "json";
            if !headers
                .keys()
                .any(|k| k.eq_ignore_ascii_case("content-type"))
            {
                req = req.header(
                    "Content-Type",
                    if json {
                        "application/json"
                    } else {
                        "application/xml"
                    },
                )
            }
            req.body(
                Env {
                    encoding: if json { Encoding::Json } else { Encoding::Xml },
                    ..env
                }
                .render(&u.data)?,
            )
        }
        "binary" => {
            if !headers
                .keys()
                .any(|k| k.eq_ignore_ascii_case("content-type"))
            {
                req = req.header("Content-Type", mime(name))
            }
            req.body(net.body(source)?)
        }
        other => return Err(format!("Unknown custom uploader body type: {other}")),
    };
    let reply = net.exchange(req)?;
    let out = Env {
        response: &reply.raw,
        response_url: &reply.url,
        headers: Some(&reply.headers),
        encoding: Encoding::Url,
        ..env
    };
    if !reply.status.is_success() {
        let message = out.render(&u.error_message).unwrap_or_default();
        return Err(format!(
            "HTTP {}: {}{}",
            reply.status,
            if message.is_empty() {
                message
            } else {
                format!("{} — ", snippet(&message))
            },
            snippet(&reply.raw)
        ));
    }
    let url = if u.url.is_empty() {
        reply.raw.trim().to_owned()
    } else {
        out.render(&u.url)?.trim().to_owned()
    };
    if url.is_empty() && !sharing && !u.url.to_ascii_lowercase().contains("{output") {
        return Err(format!(
            "{} returned no URL: {}",
            u.name,
            snippet(&reply.raw)
        ));
    }
    let thumb = out.render(&u.thumbnail_url)?;
    let deletion = out.render(&u.deletion_url)?;
    Ok(UploadResult {
        url,
        thumbnail_url: nonempty(thumb),
        deletion_url: nonempty(deletion),
        raw_response: reply.raw,
        ..Default::default()
    })
}
#[derive(Clone, Default)]
struct Editor {
    index: Option<usize>,
    draft: String,
    path: String,
    message: String,
}
impl Editor {
    fn select(&mut self, index: usize, list: &[CustomUploader]) {
        self.index = Some(index);
        self.draft = serde_json::to_string_pretty(&list[index]).unwrap_or_default();
        self.message.clear();
    }
}
pub fn custom_uploaders_ui(ui: &mut egui::Ui, list: &mut Vec<CustomUploader>) {
    let id = ui.make_persistent_id("sxcu_editor");
    let mut e = ui
        .data_mut(|d| d.get_temp::<Editor>(id))
        .unwrap_or_default();
    if e.index.is_none_or(|i| i >= list.len()) && !list.is_empty() {
        e.select(0, list)
    }
    let selected = e
        .index
        .and_then(|i| list.get(i))
        .map_or("Select an uploader", |u| u.name.as_str());
    egui::ComboBox::from_id_salt(id.with("selection"))
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (i, u) in list.iter().enumerate() {
                if ui.selectable_label(Some(i) == e.index, &u.name).clicked() {
                    e.select(i, list)
                }
            }
        });
    ui.horizontal_wrapped(|ui| {
        if ui.button("New uploader").clicked() {
            list.push(preset(
                "New uploader",
                "FileUploader",
                "",
                "MultipartFormData",
                "file",
                "{response}",
            ));
            e.select(list.len() - 1, list)
        }
        if ui
            .add_enabled(e.index.is_some(), egui::Button::new("Remove"))
            .clicked()
        {
            if let Some(i) = e.index.take().filter(|i| *i < list.len()) {
                list.remove(i);
                e.draft.clear();
            }
        }
    });
    ui.label("ShareX uploader definition (.sxcu)");
    ui.add(
        egui::TextEdit::multiline(&mut e.draft)
            .code_editor()
            .desired_rows(12)
            .desired_width(f32::INFINITY),
    );
    if ui.button("Apply changes").clicked() {
        match parse_sxcu(&e.draft) {
            Ok(u) => {
                if let Some(item) = e.index.and_then(|i| list.get_mut(i)) {
                    *item = u;
                    e.message = "Changes applied".into()
                }
            }
            Err(msg) => e.message = msg,
        }
    }
    ui.add(egui::TextEdit::singleline(&mut e.path).hint_text("Path to .sxcu file"));
    ui.horizontal(|ui| {
        if ui.button("Import").clicked() {
            match import_sxcu(Path::new(&e.path)) {
                Ok(u) => {
                    list.push(u);
                    e.select(list.len() - 1, list);
                    e.message = "Imported uploader".into()
                }
                Err(msg) => e.message = msg,
            }
        }
        if ui.button("Export").clicked() {
            e.message = match parse_sxcu(&e.draft).and_then(|u| export_sxcu(&u, Path::new(&e.path)))
            {
                Ok(()) => "Exported uploader".into(),
                Err(msg) => msg,
            };
        }
    });
    if !e.message.is_empty() {
        ui.label(&e.message);
    }
    ui.data_mut(|d| d.insert_temp(id, e));
}
