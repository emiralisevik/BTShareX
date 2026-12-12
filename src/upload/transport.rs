use super::*;
use reqwest::blocking::{multipart, Body, Client, RequestBuilder};
use reqwest::header::HeaderMap;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc, Arc,
};
use std::time::Duration;

#[derive(Clone, Copy)]
pub(super) enum Source<'a> {
    File(&'a Path),
    Text(&'a str),
}
pub(super) trait ReadSeek: Read + Seek + Send {}
impl<T: Read + Seek + Send> ReadSeek for T {}
impl Source<'_> {
    pub fn open(self) -> R<(Box<dyn ReadSeek>, u64)> {
        Ok(match self {
            Self::File(path) => {
                let f = std::fs::File::open(path)
                    .map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
                let meta = f.metadata().map_err(err)?;
                if !meta.is_file() {
                    return Err("Select a regular file to upload".into());
                }
                (Box::new(f), meta.len())
            }
            Self::Text(s) => (Box::new(Cursor::new(s.as_bytes().to_vec())), s.len() as u64),
        })
    }
}
#[derive(Default)]
struct Meter {
    sent: AtomicU64,
    total: AtomicU64,
    stop: AtomicBool,
}
struct Reader {
    inner: io::Take<Box<dyn ReadSeek>>,
    meter: Arc<Meter>,
}
impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.meter.stop.load(Ordering::Acquire) {
            return Err(io::Error::other("Cancelled"));
        }
        let n = self.inner.read(buf)?;
        if n == 0 && self.inner.limit() != 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Upload source changed during transfer",
            ));
        }
        self.meter.sent.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}
pub(super) struct Net<'a> {
    pub client: Client,
    pub ctx: &'a UploadCtx<'a>,
    meter: Arc<Meter>,
}
pub(super) struct Reply {
    pub status: reqwest::StatusCode,
    pub headers: HeaderMap,
    pub url: String,
    pub raw: String,
}
impl Reply {
    pub fn checked(self) -> R<Self> {
        if self.status.is_success() {
            Ok(self)
        } else {
            Err(format!("HTTP {}: {}", self.status, snippet(&self.raw)))
        }
    }
    pub fn json(&self) -> R<serde_json::Value> {
        serde_json::from_str(&self.raw).map_err(|e| {
            format!(
                "HTTP {}: invalid JSON ({e}): {}",
                self.status,
                snippet(&self.raw)
            )
        })
    }
    pub fn result(self, url: String) -> UploadResult {
        UploadResult {
            url,
            raw_response: self.raw,
            ..Default::default()
        }
    }
    pub fn field(&self, ptr: &str) -> R<String> {
        self.json()?
            .pointer(ptr)
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| {
                format!(
                    "HTTP {}: response missing {ptr}: {}",
                    self.status,
                    snippet(&self.raw)
                )
            })
    }
}
pub(super) fn snippet(s: &str) -> String {
    s.trim().chars().take(400).collect()
}
impl<'a> Net<'a> {
    pub fn new(ctx: &'a UploadCtx<'a>) -> R<Self> {
        ctx.check()?;
        let mut b = Client::builder()
            .user_agent("BTShareX/1.0")
            .timeout(ctx.timeout())
            .no_proxy();
        if !ctx.proxy.trim().is_empty() {
            b = b.proxy(reqwest::Proxy::all(ctx.proxy).map_err(|_| "Invalid upload proxy URL")?)
        }
        Ok(Self {
            client: b.build().map_err(err)?,
            ctx,
            meter: Arc::default(),
        })
    }
    pub fn range(
        &self,
        mut reader: Box<dyn ReadSeek>,
        total: u64,
        offset: u64,
        len: u64,
    ) -> R<impl Read + Send + 'static> {
        reader.seek(SeekFrom::Start(offset)).map_err(err)?;
        self.meter.sent.store(offset, Ordering::Relaxed);
        self.meter.total.store(total, Ordering::Relaxed);
        Ok(Reader {
            inner: reader.take(len),
            meter: self.meter.clone(),
        })
    }
    pub fn reader(&self, src: Source) -> R<(impl Read + Send + 'static, u64)> {
        let (r, len) = src.open()?;
        Ok((self.range(r, len, 0, len)?, len))
    }
    pub fn body(&self, src: Source) -> R<Body> {
        let (r, n) = self.reader(src)?;
        Ok(Body::sized(r, n))
    }
    pub fn part(&self, src: Source, name: &str) -> R<multipart::Part> {
        let (r, n) = self.reader(src)?;
        multipart::Part::reader_with_length(r, n)
            .file_name(name.to_owned())
            .mime_str(mime(name))
            .map_err(err)
    }
    pub fn form(&self, src: Source, name: &str, key: &str) -> R<multipart::Form> {
        Ok(multipart::Form::new().part(key.to_owned(), self.part(src, name)?))
    }
    pub fn exchange(&self, req: RequestBuilder) -> R<Reply> {
        self.ctx.check()?;
        // reqwest owns its body reader. Relay progress on the calling thread so
        // neither the callback nor the caller's cancellation flag needs 'static.
        let (tx, rx) = mpsc::sync_channel(1);
        let meter = self.meter.clone();
        let response = std::thread::scope(|scope| {
            scope.spawn(move || {
                let fetch = || -> R<Reply> {
                    let mut r = req.send().map_err(|e| e.without_url().to_string())?;
                    let status = r.status();
                    let headers = r.headers().clone();
                    let url = r.url().to_string();
                    let mut bytes = Vec::new();
                    let mut buf = [0; 8192];
                    loop {
                        if meter.stop.load(Ordering::Acquire) {
                            return Err("Cancelled".into());
                        }
                        let n = r.read(&mut buf).map_err(err)?;
                        if n == 0 {
                            break;
                        }
                        bytes.extend_from_slice(&buf[..n]);
                        if !status.is_success() && bytes.len() >= 64 * 1024 {
                            break;
                        }
                    }
                    Ok(Reply {
                        status,
                        headers,
                        url,
                        raw: String::from_utf8_lossy(&bytes).into_owned(),
                    })
                };
                let _ = tx.send(fetch());
            });
            let total = self.meter.total.load(Ordering::Relaxed);
            let mut last = None;
            loop {
                if self.ctx.cancel.load(Ordering::Acquire) {
                    self.meter.stop.store(true, Ordering::Release)
                }
                let sent = self.meter.sent.load(Ordering::Relaxed);
                if total > 0 && last != Some(sent) {
                    (self.ctx.progress)(sent, total);
                    last = Some(sent)
                }
                match rx.recv_timeout(Duration::from_millis(32)) {
                    Ok(reply) => {
                        let sent = self.meter.sent.load(Ordering::Relaxed);
                        if total > 0 && last != Some(sent) {
                            (self.ctx.progress)(sent, total)
                        }
                        break reply;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        break Err("Upload worker stopped".into())
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        });
        self.meter.total.store(0, Ordering::Relaxed);
        self.ctx.check()?;
        response
    }
    pub fn send(&self, req: RequestBuilder) -> R<Reply> {
        self.exchange(req)?.checked()
    }
}
pub(super) fn mime(name: &str) -> &'static str {
    match name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        "txt" | "log" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        _ => "application/octet-stream",
    }
}
