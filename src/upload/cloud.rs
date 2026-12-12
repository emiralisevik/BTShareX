use super::*;
use reqwest::blocking::{multipart, Body};
use serde_json::{json, Value};
use std::io::{Cursor, Read};

pub(super) fn upload(dest: &str, src: Source, name: &str, net: &Net) -> R<UploadResult> {
    let a = net.ctx.accounts;
    let c = &net.client;
    match dest {
        "Azure Blob Storage" => {
            let account = required(&a.azure_account, "Azure storage account")?;
            if !account
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            {
                return Err("Invalid Azure storage account name".into());
            }
            let url = format!(
                "https://{account}.blob.core.windows.net/{}/{}",
                enc(required(&a.azure_container, "Azure container")?),
                enc(name)
            );
            let sas = required(a.azure_sas.trim_start_matches('?'), "Azure SAS token")?;
            let reply = net.send(
                c.put(format!("{url}?{sas}"))
                    .header("x-ms-blob-type", "BlockBlob")
                    .header("Content-Type", mime(name))
                    .body(net.body(src)?),
            )?;
            Ok(reply.result(url))
        }
        "Dropbox" => dropbox(src, name, net),
        "OneDrive" => onedrive(src, name, net),
        "Google Drive" => google_drive(src, name, net),
        "Box" => {
            let token = required(&a.box_token, "Box access token")?;
            let meta = json!({"name":name,"parent":{"id":a.box_folder}}).to_string();
            let form = multipart::Form::new()
                .text("attributes", meta)
                .part("file", net.part(src, name)?);
            let upload = net.send(
                c.post("https://upload.box.com/api/2.0/files/content")
                    .bearer_auth(token)
                    .multipart(form),
            )?;
            let id = enc(&upload.field("/entries/0/id")?);
            let r = net.send(
                c.put(format!("https://api.box.com/2.0/files/{id}"))
                    .bearer_auth(token)
                    .json(&json!({"shared_link":{"access":"open"}})),
            )?;
            Ok(upload.result(r.field("/shared_link/url")?))
        }
        "Pushbullet" => push_file(src, name, net),
        "Seafile" => seafile(src, name, net),
        "Nextcloud/ownCloud" => {
            let base = required(&a.nextcloud_url, "Nextcloud server URL")?.trim_end_matches('/');
            let user = required(&a.nextcloud_user, "Nextcloud username")?;
            let pass = required(&a.nextcloud_pass, "Nextcloud app password")?;
            let path = remote_path(&a.nextcloud_dir, name);
            let put = format!(
                "{base}/remote.php/dav/files/{}{}",
                enc(user),
                encode_path(&path)
            );
            let upload = net.send(
                c.put(put)
                    .basic_auth(user, Some(pass))
                    .header("Content-Type", mime(name))
                    .body(net.body(src)?),
            )?;
            let r = net.send(
                c.post(format!(
                    "{base}/ocs/v2.php/apps/files_sharing/api/v1/shares"
                ))
                .basic_auth(user, Some(pass))
                .header("OCS-APIRequest", "true")
                .query(&[("format", "json")])
                .form(&[
                    ("path", path.as_str()),
                    ("shareType", "3"),
                    ("permissions", "1"),
                ]),
            )?;
            Ok(upload.result(r.field("/ocs/data/url")?))
        }
        "Plik" => plik(src, name, net),
        "Streamable" => {
            let req = c.post("https://api.streamable.com/upload").basic_auth(
                required(&a.streamable_user, "Streamable email")?,
                Some(required(&a.streamable_pass, "Streamable password")?),
            );
            let r = net.send(req.multipart(net.form(src, name, "file")?))?;
            let url = format!("https://streamable.com/{}", enc(&r.field("/shortcode")?));
            Ok(r.result(url))
        }
        _ => Err(format!("Unknown file host: {dest}")),
    }
}
fn range_body(net: &Net, src: Source, total: u64, offset: u64, len: u64) -> R<Body> {
    let (reader, current) = src.open()?;
    if current != total {
        return Err("Upload source size changed".into());
    }
    Ok(Body::sized(net.range(reader, total, offset, len)?, len))
}
fn onedrive(src: Source, name: &str, net: &Net) -> R<UploadResult> {
    let a = net.ctx.accounts;
    let c = &net.client;
    let token = required(&a.onedrive_token, "OneDrive access token")?;
    let path = encode_path(&remote_path(&a.onedrive_dir, name));
    let root = format!("https://graph.microsoft.com/v1.0/me/drive/root:{path}:");
    let (_, total) = src.open()?;
    let upload = if total <= 4 * 1024 * 1024 {
        net.send(
            c.put(format!("{root}/content"))
                .bearer_auth(token)
                .header("Content-Type", mime(name))
                .body(net.body(src)?),
        )?
    } else {
        let r = net.send(
            c.post(format!("{root}/createUploadSession"))
                .bearer_auth(token)
                .json(&json!({"item":{"@microsoft.graph.conflictBehavior":"rename","name":name}})),
        )?;
        let url = r.field("/uploadUrl")?;
        let mut pos = 0;
        loop {
            let len = (total - pos).min(16 * 320 * 1024);
            let r = net.send(
                c.put(&url)
                    .header(
                        "Content-Range",
                        format!("bytes {pos}-{}/{total}", pos + len - 1),
                    )
                    .body(range_body(net, src, total, pos, len)?),
            )?;
            if r.status != reqwest::StatusCode::ACCEPTED {
                break r;
            }
            let next = r
                .field("/nextExpectedRanges/0")?
                .split('-')
                .next()
                .unwrap_or("")
                .parse::<u64>()
                .map_err(err)?;
            if next <= pos || next >= total {
                return Err(format!("Unexpected OneDrive upload offset {next}"));
            }
            pos = next;
        }
    };
    let id = enc(&upload.field("/id")?);
    let r = net.send(
        c.post(format!(
            "https://graph.microsoft.com/v1.0/me/drive/items/{id}/createLink"
        ))
        .bearer_auth(token)
        .json(&json!({"type":"view","scope":"anonymous"})),
    )?;
    Ok(upload.result(r.field("/link/webUrl")?))
}
fn google_drive(src: Source, name: &str, net: &Net) -> R<UploadResult> {
    let a = net.ctx.accounts;
    let token = required(&a.drive_token, "Google Drive access token")?;
    let c = &net.client;
    let mut meta = json!({"name":name});
    if !a.drive_folder.is_empty() {
        meta["parents"] = json!([a.drive_folder])
    }
    let endpoint = "https://www.googleapis.com/upload/drive/v3/files";
    let (_, size) = src.open()?;
    let upload = if size <= 5 * 1024 * 1024 {
        let boundary = format!("btsharex-{:032x}", rand::random::<u128>());
        let start=format!("--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{meta}\r\n--{boundary}\r\nContent-Type: {}\r\n\r\n",mime(name)).into_bytes();
        let end = format!("\r\n--{boundary}--\r\n").into_bytes();
        let (reader, n) = net.reader(src)?;
        let len = start.len() as u64 + n + end.len() as u64;
        let body = Cursor::new(start).chain(reader).chain(Cursor::new(end));
        net.send(
            c.post(endpoint)
                .query(&[("uploadType", "multipart"), ("fields", "id,webViewLink")])
                .bearer_auth(token)
                .header(
                    "Content-Type",
                    format!("multipart/related; boundary={boundary}"),
                )
                .body(Body::sized(body, len)),
        )?
    } else {
        let init = net.send(
            c.post(endpoint)
                .bearer_auth(token)
                .query(&[("uploadType", "resumable"), ("fields", "id,webViewLink")])
                .header("X-Upload-Content-Type", mime(name))
                .header("X-Upload-Content-Length", size)
                .json(&meta),
        )?;
        let location = init
            .headers
            .get("location")
            .ok_or("Google Drive omitted the upload session URL")?
            .to_str()
            .map_err(err)?;
        net.send(
            c.put(location)
                .header("Content-Type", mime(name))
                .body(net.body(src)?),
        )?
    };
    let id = enc(&upload.field("/id")?);
    if a.drive_public {
        net.send(
            c.post(format!(
                "https://www.googleapis.com/drive/v3/files/{id}/permissions"
            ))
            .bearer_auth(token)
            .json(&json!({"type":"anyone","role":"reader"})),
        )?;
    }
    let link = upload
        .field("/webViewLink")
        .unwrap_or_else(|_| format!("https://drive.google.com/open?id={id}"));
    Ok(upload.result(link))
}
// Dropbox-API-Arg is an HTTP header. Encode non-ASCII UTF-16 code units as JSON escapes.
fn dropbox_arg(arg: &Value) -> String {
    let mut out = String::new();
    for ch in arg.to_string().chars() {
        if ch.is_ascii() {
            out.push(ch)
        } else {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                out.push_str(&format!("\\u{unit:04x}"))
            }
        }
    }
    out
}
fn dropbox(src: Source, name: &str, net: &Net) -> R<UploadResult> {
    let a = net.ctx.accounts;
    let token = required(&a.dropbox_token, "Dropbox access token")?;
    let c = &net.client;
    let path = remote_path(&a.dropbox_dir, name);
    let commit = json!({"path":path,"mode":"add","autorename":true,"mute":true});
    let post = |route: &str, arg: &Value| {
        c.post(format!("https://content.dropboxapi.com/2/files/{route}"))
            .bearer_auth(token)
            .header("Dropbox-API-Arg", dropbox_arg(arg))
            .header("Content-Type", "application/octet-stream")
    };
    let (_, total) = src.open()?;
    const CHUNK: u64 = 8 * 1024 * 1024;
    let upload = if total <= CHUNK {
        net.send(post("upload", &commit).body(net.body(src)?))?
    } else {
        let start = net.send(
            post("upload_session/start", &json!({"close":false}))
                .body(range_body(net, src, total, 0, CHUNK)?),
        )?;
        let session = start.field("/session_id")?;
        let mut pos = CHUNK;
        loop {
            let len = (total - pos).min(CHUNK);
            let cursor = json!({"session_id":session,"offset":pos});
            let body = range_body(net, src, total, pos, len)?;
            if pos + len == total {
                break net.send(
                    post(
                        "upload_session/finish",
                        &json!({"cursor":cursor,"commit":commit}),
                    )
                    .body(body),
                )?;
            }
            net.send(
                post(
                    "upload_session/append_v2",
                    &json!({"cursor":cursor,"close":false}),
                )
                .body(body),
            )?;
            pos += len;
        }
    };
    let path = upload.field("/path_display")?;
    let share = net.exchange(
        c.post("https://api.dropboxapi.com/2/sharing/create_shared_link_with_settings")
            .bearer_auth(token)
            .json(&json!({"path":path})),
    )?;
    let link = if share.status.as_u16() == 409 && share.raw.contains("shared_link_already_exists") {
        let existing = net.send(
            c.post("https://api.dropboxapi.com/2/sharing/list_shared_links")
                .bearer_auth(token)
                .json(&json!({"path":path,"direct_only":true})),
        )?;
        existing.field("/links/0/url")?
    } else {
        share.checked()?.field("/url")?
    };
    Ok(upload.result(link))
}
fn send_push(mut data: Value, net: &Net) -> R<Reply> {
    let a = net.ctx.accounts;
    if !a.pushbullet_device.is_empty() {
        data["device_iden"] = json!(a.pushbullet_device)
    }
    net.send(
        net.client
            .post("https://api.pushbullet.com/v2/pushes")
            .header(
                "Access-Token",
                required(&a.pushbullet_token, "Pushbullet access token")?,
            )
            .json(&data),
    )
}
pub(super) fn push_link(url: &str, net: &Net) -> R<()> {
    send_push(json!({"type":"link","url":url}), net)?;
    Ok(())
}
fn push_file(src: Source, name: &str, net: &Net) -> R<UploadResult> {
    let token = required(
        &net.ctx.accounts.pushbullet_token,
        "Pushbullet access token",
    )?;
    let info = net.send(
        net.client
            .post("https://api.pushbullet.com/v2/upload-request")
            .header("Access-Token", token)
            .json(&json!({"file_name":name,"file_type":mime(name)})),
    )?;
    let upload = info.field("/upload_url")?;
    let link = info.field("/file_url")?;
    let mut form = multipart::Form::new();
    if let Some(fields) = info.json()?["data"].as_object() {
        for (k, v) in fields {
            if let Some(value) = v.as_str() {
                form = form.text(k.clone(), value.to_owned());
            }
        }
    }
    net.send(
        net.client
            .post(upload)
            .multipart(form.part("file", net.part(src, name)?)),
    )?;
    let push = send_push(
        json!({"type":"file","file_name":name,"file_type":mime(name),"file_url":link}),
        net,
    )?;
    Ok(push.result(link))
}
fn seafile(src: Source, name: &str, net: &Net) -> R<UploadResult> {
    let a = net.ctx.accounts;
    let c = &net.client;
    let server = required(&a.seafile_url, "Seafile server URL")?
        .trim_end_matches('/')
        .trim_end_matches("/api2");
    let repo = required(&a.seafile_repo, "Seafile library ID")?;
    let auth = format!(
        "Token {}",
        required(&a.seafile_token, "Seafile access token")?
    );
    let folder = format!("/{}", a.seafile_dir.trim_matches('/'));
    let r = net.send(
        c.get(format!("{server}/api2/repos/{}/upload-link/", enc(repo)))
            .header("Authorization", &auth)
            .query(&[("p", &folder)]),
    )?;
    let upload_url = r
        .json()?
        .as_str()
        .ok_or("Seafile omitted the upload URL")?
        .to_owned();
    let form = net
        .form(src, name, "file")?
        .text("parent_dir", folder.clone())
        .text("replace", "1");
    let mut req = c.post(&upload_url);
    if http_url(server)?.origin() == http_url(&upload_url)?.origin() {
        req = req.header("Authorization", &auth)
    }
    let upload = net.send(req.multipart(form))?;
    let path = remote_path(&folder, name);
    let r = net.exchange(
        c.post(format!("{server}/api/v2.1/share-links/"))
            .header("Authorization", &auth)
            .json(&json!({"repo_id":repo,"path":path})),
    )?;
    let link = if r.status.as_u16() == 409 {
        let r = net.send(
            c.get(format!("{server}/api/v2.1/share-links/"))
                .header("Authorization", &auth)
                .query(&[("repo_id", repo), ("path", &path)]),
        )?;
        r.field("/0/link")?
    } else {
        r.checked()?.field("/link")?
    };
    Ok(upload.result(link))
}
fn plik(src: Source, name: &str, net: &Net) -> R<UploadResult> {
    let a = net.ctx.accounts;
    let base = required(&a.plik_url, "Plik server URL")?.trim_end_matches('/');
    let (_, len) = src.open()?;
    let meta = json!({"files":{"0":{"fileName":name,"fileType":mime(name),"fileSize":len}}});
    let mut req = net.client.post(format!("{base}/upload")).json(&meta);
    if !a.plik_token.is_empty() {
        req = req.header("X-PlikToken", &a.plik_token)
    }
    let r = net.send(req)?;
    let data = r.json()?;
    let entry = data["files"]
        .as_array()
        .and_then(|v| v.first())
        .or_else(|| data["files"].as_object().and_then(|v| v.values().next()))
        .ok_or("Plik returned no file entry")?;
    let file_id = entry["id"].as_str().ok_or("Plik omitted the file ID")?;
    let url = format!(
        "{base}/file/{}/{}/{}",
        enc(&r.field("/id")?),
        enc(file_id),
        enc(name)
    );
    let upload = net.send(
        net.client
            .post(&url)
            .header("X-UploadToken", r.field("/uploadToken")?)
            .multipart(net.form(src, name, "file")?),
    )?;
    Ok(upload.result(url))
}
