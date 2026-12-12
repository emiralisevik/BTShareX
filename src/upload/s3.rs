use super::*;
use chrono::Utc;
use hmac::{Hmac, Mac};
use reqwest::blocking::Body;
use sha2::{Digest, Sha256};
use std::io::Read;

fn mac(key: &[u8], msg: &str) -> R<Vec<u8>> {
    let mut h = Hmac::<Sha256>::new_from_slice(key).map_err(err)?;
    h.update(msg.as_bytes());
    Ok(h.finalize().into_bytes().to_vec())
}
// Callers provide normalized lower-case header names, sorted by name.
fn authorization(
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    hash: &str,
    date: &str,
    a: &S3Account,
) -> R<String> {
    let day = date.get(..8).ok_or("Invalid signing timestamp")?;
    let scope = format!("{day}/{}/s3/aws4_request", a.region);
    let signed = headers
        .iter()
        .map(|(k, _)| *k)
        .collect::<Vec<_>>()
        .join(";");
    let lines = headers
        .iter()
        .map(|(k, v)| {
            format!(
                "{k}:{}\n",
                v.split_whitespace().collect::<Vec<_>>().join(" ")
            )
        })
        .collect::<String>();
    let canonical = format!("{method}\n{path}\n\n{lines}\n{signed}\n{hash}");
    let sign = format!(
        "AWS4-HMAC-SHA256\n{date}\n{scope}\n{}",
        hex::encode(Sha256::digest(canonical.as_bytes()))
    );
    let date_key = mac(format!("AWS4{}", a.secret_key).as_bytes(), day)?;
    let region_key = mac(&date_key, &a.region)?;
    let service_key = mac(&region_key, "s3")?;
    let key = mac(&service_key, "aws4_request")?;
    Ok(format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope},SignedHeaders={signed},Signature={}",
        a.access_key,
        hex::encode(mac(&key, &sign)?)
    ))
}
pub(super) fn upload(a: &S3Account, src: Source, name: &str, net: &Net) -> R<UploadResult> {
    required(&a.bucket, "bucket")?;
    required(&a.region, "S3 region")?;
    required(&a.access_key, "HMAC access key")?;
    required(&a.secret_key, "HMAC secret")?;
    let endpoint = if a.endpoint.is_empty() {
        format!("https://s3.{}.amazonaws.com", a.region)
    } else {
        a.endpoint.clone()
    };
    let mut base = http_url(&endpoint)?;
    if base.query().is_some() || base.fragment().is_some() {
        return Err("Use an S3 endpoint without a query string or fragment".into());
    }
    if !a.path_style {
        let host = base.host_str().ok_or("Missing S3 endpoint host")?;
        base.set_host(Some(&format!("{}.{host}", a.bucket)))
            .map_err(err)?;
    }
    let prefix = crate::namepattern::parse(&a.prefix, &Default::default());
    let key = remote_path(&prefix, name);
    if key.split('/').any(|p| matches!(p, "." | "..")) {
        return Err("S3 object prefix contains a relative path component".into());
    }
    let key = encode_path(&key);
    let bucket = if a.path_style {
        format!("/{}", enc(&a.bucket))
    } else {
        String::new()
    };
    let url = http_url(&format!(
        "{}{bucket}{key}",
        base.as_str().trim_end_matches('/')
    ))?;
    let (mut file, len) = src.open()?;
    let mut hasher = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        net.ctx.check()?;
        let n = file.read(&mut buf).map_err(err)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let hash = hex::encode(hasher.finalize());
    let date = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let mut host = url.host_str().ok_or("Missing S3 endpoint host")?.to_owned();
    if let Some(port) = url.port() {
        host.push_str(&format!(":{port}"))
    }
    let headers = [
        ("host", host.as_str()),
        ("x-amz-content-sha256", &hash),
        ("x-amz-date", &date),
    ];
    let auth = authorization("PUT", url.path(), &headers, &hash, &date, a)?;
    let body = Body::sized(net.range(file, len, 0, len)?, len);
    let reply = net.send(
        net.client
            .put(url.clone())
            .header("Authorization", auth)
            .header("x-amz-content-sha256", hash)
            .header("x-amz-date", date)
            .header("Content-Type", mime(name))
            .body(body),
    )?;
    let public = if a.public_url.is_empty() {
        url.to_string()
    } else {
        format!("{}{key}", a.public_url.trim_end_matches('/'))
    };
    Ok(reply.result(public))
}
#[cfg(test)]
mod tests {
    use super::*;
    // AWS S3 API Reference, "Signature Calculations for the Authorization Header", Example GET Object.
    #[test]
    fn aws_documented_get_object() -> R<()> {
        let a = S3Account {
            access_key: "AKIAIOSFODNN7EXAMPLE".into(),
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
            ..Default::default()
        };
        let date = "20130524T000000Z";
        let hash = hex::encode(Sha256::digest(b""));
        let headers = [
            ("host", "examplebucket.s3.amazonaws.com"),
            ("range", "bytes=0-9"),
            ("x-amz-content-sha256", &hash),
            ("x-amz-date", date),
        ];
        assert_eq!(authorization("GET","/test.txt",&headers,&hash,date,&a)?,"AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,SignedHeaders=host;range;x-amz-content-sha256;x-amz-date,Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41");
        Ok(())
    }
}
