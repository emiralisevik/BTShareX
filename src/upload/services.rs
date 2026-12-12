use super::*;
use serde_json::json;
pub(super) fn upload(dest: &str, src: Source, name: &str, net: &Net) -> R<UploadResult> {
    let a = net.ctx.accounts;
    let c = &net.client;
    match dest {
        "Imgur" => {
            let auth = if a.imgur_token.is_empty() {
                format!(
                    "Client-ID {}",
                    required(&a.imgur_id, "Imgur client ID or OAuth token")?
                )
            } else {
                format!("Bearer {}", a.imgur_token)
            };
            let reply = net.send(
                c.post("https://api.imgur.com/3/upload")
                    .header("Authorization", auth)
                    .multipart(net.form(src, name, "image")?),
            )?;
            let url = reply.field("/data/link")?;
            let data = reply.json()?;
            let mut r = reply.result(url);
            r.thumbnail_url = data["data"]["id"]
                .as_str()
                .map(|id| format!("https://i.imgur.com/{id}m.jpg"));
            r.deletion_url = data["data"]["deletehash"]
                .as_str()
                .map(|id| format!("https://imgur.com/delete/{id}"));
            Ok(r)
        }
        "Chevereto" => {
            let key = required(&a.chevereto_key, "Chevereto API key")?;
            let form = net
                .form(src, name, "source")?
                .text("format", "json")
                .text("key", key.to_owned());
            let reply = net.send(
                c.post(required(&a.chevereto_url, "Chevereto upload endpoint")?)
                    .header("X-API-Key", key)
                    .multipart(form),
            )?;
            let url = reply.field("/image/url")?;
            let thumb = reply.field("/image/thumb/url").ok();
            let deletion = reply.field("/image/delete_url").ok();
            let mut r = reply.result(url);
            r.thumbnail_url = thumb;
            r.deletion_url = deletion;
            Ok(r)
        }
        _ => {
            let Source::Text(text) = src else {
                return Err(format!("{dest} requires text"));
            };
            let(reply,path)=match dest{
                "Pastebin"=>{
                    let mut form=vec![("api_option","paste"),("api_dev_key",required(&a.pastebin_dev,"Pastebin developer key")?),("api_paste_code",text),("api_paste_name",name)];
                    if !a.pastebin_user.is_empty(){form.push(("api_user_key",&a.pastebin_user))}
                    let r=net.send(c.post("https://pastebin.com/api/api_post.php").form(&form))?;
                    let url=r.raw.trim().to_owned();if http_url(&url).is_err(){return Err(format!("Pastebin (HTTP {}): {}",r.status,snippet(&r.raw)))}
                    return Ok(r.result(url))
                }
                "GitHub Gist"=>(net.send(c.post("https://api.github.com/gists").bearer_auth(required(&a.gist_token,"GitHub Gist token")?).json(&json!({"public":a.gist_public,"files":{(name):{"content":text}}})))?,"/html_url"),
                "Paste.ee"=>(net.send(c.post("https://api.paste.ee/v1/pastes").header("X-Auth-Token",required(&a.pasteee_key,"Paste.ee API key")?).json(&json!({"description":name,"encrypted":false,"expiration":"never","sections":[{"name":name,"syntax":"autodetect","contents":text}]})))?,"/link"),
                _=>return Err(format!("Unknown text uploader: {dest}")),
            };
            let url = reply.field(path)?;
            Ok(reply.result(url))
        }
    }
}
pub(super) fn shorten(dest: &str, url: &str, net: &Net) -> R<String> {
    let a = net.ctx.accounts;
    let c = &net.client;
    match dest {
        "Bitly" => net
            .send(
                c.post("https://api-ssl.bitly.com/v4/shorten")
                    .bearer_auth(required(&a.bitly_token, "Bitly access token")?)
                    .json(&json!({"long_url":url})),
            )?
            .field("/link"),
        "Polr" => {
            let mut req = c
                .get(required(&a.polr_url, "Polr shorten endpoint")?)
                .query(&[("url", url)]);
            if !a.polr_key.is_empty() {
                req = req.query(&[("key", &a.polr_key)])
            }
            Ok(net.send(req)?.raw.trim().into())
        }
        "YOURLS" => net
            .send(
                c.post(required(&a.yourls_url, "YOURLS API endpoint")?)
                    .form(&[
                        ("action", "shorturl"),
                        ("format", "json"),
                        ("signature", required(&a.yourls_key, "YOURLS signature")?),
                        ("url", url),
                    ]),
            )?
            .field("/shorturl"),
        "Kutt" => net
            .send(
                c.post(format!("{}/api/v2/links", a.kutt_url.trim_end_matches('/')))
                    .header("X-API-Key", required(&a.kutt_key, "Kutt API key")?)
                    .json(&json!({"target":url})),
            )?
            .field("/link"),
        "Zero width" => {
            let mut req = c.post(&a.zero_api).json(&json!({"url":url}));
            if !a.zero_token.is_empty() {
                req = req.bearer_auth(&a.zero_token)
            }
            let r = net.send(req)?;
            if let Ok(link) = r.field("/url") {
                return Ok(link);
            }
            Ok(format!(
                "{}/{}",
                a.zero_base.trim_end_matches('/'),
                r.field("/short")?.trim_start_matches('/')
            ))
        }
        _ => Err(format!("Unknown URL shortener: {dest}")),
    }
}
pub(super) fn email(recipient: &str, url: &str) {
    crate::platform::open_url(&format!("mailto:{}?body={}", enc(recipient), enc(url)));
}
pub(super) fn browser_share(dest: &str, url: &str) -> R<()> {
    let u = enc(url);
    let link = match dest {
        "Email" => {
            email("", url);
            return Ok(());
        }
        "Twitter/X" => format!("https://twitter.com/intent/tweet?url={u}"),
        "Facebook" => format!("https://www.facebook.com/sharer/sharer.php?u={u}"),
        "Reddit" => format!("https://www.reddit.com/submit?url={u}"),
        "LinkedIn" => format!("https://www.linkedin.com/sharing/share-offsite/?url={u}"),
        "Pinterest" => format!("https://pinterest.com/pin/create/button/?url={u}&media={u}"),
        "Tumblr" => format!("https://www.tumblr.com/share/link?url={u}"),
        "VK" => format!("https://vk.com/share.php?url={u}"),
        "Google Lens" => format!("https://lens.google.com/uploadbyurl?url={u}"),
        "Bing Visual Search" => {
            format!("https://www.bing.com/images/search?view=detailv2&iss=sbi&q=imgurl:{u}")
        }
        _ => return Err(format!("Unknown sharing destination: {dest}")),
    };
    crate::platform::open_url(&link);
    Ok(())
}
