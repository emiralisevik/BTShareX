use super::*;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Instant;

fn copy(src: Source, out: &mut impl Write, ctx: &UploadCtx) -> R<u64> {
    let (mut reader, total) = src.open()?;
    let mut buf = [0; 65536];
    let mut sent = 0;
    (ctx.progress)(0, total);
    loop {
        ctx.check()?;
        let n = reader.read(&mut buf).map_err(err)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(err)?;
        sent += n as u64;
        (ctx.progress)(sent, total);
    }
    ctx.check()?;
    out.flush().map_err(err)?;
    if sent != total {
        return Err("Upload source size changed".into());
    }
    Ok(sent)
}
struct Temporary(PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn temporary(dir: &Path) -> R<(Temporary, File)> {
    let path = dir.join(format!(".btsharex-{:032x}.part", rand::random::<u128>()));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(err)?;
    Ok((Temporary(path), file))
}
fn public_url(base: &str, name: &str) -> R<String> {
    let mut url = http_url(required(base, "HTTP base URL for the remote directory")?)?;
    url.path_segments_mut()
        .map_err(|_| "Invalid public base URL")?
        .pop_if_empty()
        .push(name);
    Ok(url.into())
}
pub(super) fn upload(dest: &str, src: Source, name: &str, ctx: &UploadCtx) -> R<UploadResult> {
    let a = ctx.accounts;
    let url = match dest {
        "Shared folder" => {
            let folder = Path::new(required(&a.shared_dir, "shared folder")?);
            if name.contains([':', '*', '?', '"', '<', '>', '|']) || name.ends_with(['.', ' ']) {
                return Err("Invalid Windows destination file name".into());
            }
            let path = std::path::absolute(folder.join(name)).map_err(err)?;
            let url = if a.shared_base.is_empty() {
                reqwest::Url::from_file_path(&path)
                    .map_err(|_| "Invalid shared file path")?
                    .to_string()
            } else {
                public_url(&a.shared_base, name)?
            };
            std::fs::create_dir_all(folder).map_err(err)?;
            let (temp, mut out) = temporary(folder)?;
            copy(src, &mut out, ctx)?;
            out.sync_all().map_err(err)?;
            drop(out);
            ctx.check()?;
            std::fs::rename(&temp.0, &path)
                .map_err(|e| format!("Cannot publish {}: {e}", path.display()))?;
            url
        }
        "FTP" => {
            let url = public_url(&a.ftp_base, name)?;
            ftp(src, name, ctx)?;
            url
        }
        "SFTP" => {
            let url = public_url(&a.sftp_base, name)?;
            scp(src, name, ctx)?;
            url
        }
        _ => return Err(format!("Unknown local transfer: {dest}")),
    };
    Ok(UploadResult {
        url,
        ..Default::default()
    })
}
fn port(value: &str) -> R<u16> {
    value
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|v| *v != 0)
        .ok_or_else(|| "Enter a port between 1 and 65535".into())
}
struct Control<'a> {
    socket: BufReader<TcpStream>,
    ctx: &'a UploadCtx<'a>,
}
impl Control<'_> {
    fn reply(&mut self) -> R<(u16, String)> {
        let mut lines = String::new();
        let mut expected = None;
        loop {
            self.ctx.check()?;
            let mut line = Vec::new();
            let n = (&mut self.socket)
                .take(8192)
                .read_until(b'\n', &mut line)
                .map_err(err)?;
            if n == 0 || !line.ends_with(b"\n") {
                return Err("FTP server closed the connection or sent an invalid reply".into());
            }
            let line = String::from_utf8_lossy(&line);
            lines.push_str(&line);
            if lines.len() > 65536 {
                return Err("FTP reply too long".into());
            }
            let code = line.get(..3).and_then(|s| s.parse::<u16>().ok());
            if expected.is_none() {
                expected = Some(code.ok_or("Invalid FTP reply code")?)
            }
            if code == expected
                && line.as_bytes().get(3) != Some(&b'-')
                && matches!(line.as_bytes().get(3), Some(b' ' | b'\r' | b'\n'))
            {
                return Ok((
                    expected.ok_or("Missing FTP reply code")?,
                    lines.trim().to_owned(),
                ));
            }
        }
    }
    fn cmd(&mut self, verb: &str, param: &str) -> R<(u16, String)> {
        self.ctx.check()?;
        if param.chars().any(char::is_control) {
            return Err("FTP command contains a control character".into());
        }
        let socket = self.socket.get_mut();
        if param.is_empty() {
            write!(socket, "{verb}\r\n")
        } else {
            write!(socket, "{verb} {param}\r\n")
        }
        .map_err(err)?;
        self.reply()
    }
    fn expect(reply: (u16, String), codes: &[u16]) -> R<String> {
        if codes.contains(&reply.0) {
            Ok(reply.1)
        } else {
            Err(format!("FTP: {}", snippet(&reply.1)))
        }
    }
    fn connect_data(&mut self) -> R<TcpStream> {
        let peer = self.socket.get_ref().peer_addr().map_err(err)?.ip();
        let reply = self.cmd("EPSV", "")?;
        let port = if reply.0 == 229 {
            let parts = parenthesized(&reply.1)?;
            let d = parts.chars().next().ok_or("Malformed EPSV reply")?;
            parts
                .split(d)
                .nth(3)
                .ok_or("Missing EPSV data port")?
                .parse::<u16>()
                .map_err(err)?
        } else {
            let reply = Self::expect(self.cmd("PASV", "")?, &[227])?;
            let values = parenthesized(&reply)?
                .split(',')
                .map(|s| s.trim().parse::<u8>())
                .collect::<Result<Vec<_>, _>>()
                .map_err(err)?;
            if values.len() != 6 {
                return Err("Malformed PASV address".into());
            }
            u16::from_be_bytes([values[4], values[5]])
        };
        // NAT servers frequently advertise an unroutable address in PASV. Both
        // passive commands should connect back to the control peer.
        let data = TcpStream::connect_timeout(&SocketAddr::new(peer, port), self.ctx.timeout())
            .map_err(err)?;
        data.set_write_timeout(Some(self.ctx.timeout()))
            .map_err(err)?;
        Ok(data)
    }
}
fn parenthesized(s: &str) -> R<&str> {
    s.rsplit_once('(')
        .and_then(|(_, s)| s.split_once(')'))
        .map(|(s, _)| s)
        .ok_or_else(|| "Invalid FTP passive reply".into())
}
fn ftp(src: Source, name: &str, ctx: &UploadCtx) -> R<()> {
    let a = ctx.accounts;
    let host = required(&a.ftp_host, "FTP hostname")?;
    let addresses = (host, port(&a.ftp_port)?).to_socket_addrs().map_err(err)?;
    let mut last = "No address found for FTP server".to_owned();
    let mut stream = None;
    for addr in addresses {
        ctx.check()?;
        match TcpStream::connect_timeout(&addr, ctx.timeout()) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) => last = err(e),
        }
    }
    let socket = stream.ok_or(last)?;
    socket.set_read_timeout(Some(ctx.timeout())).map_err(err)?;
    socket.set_write_timeout(Some(ctx.timeout())).map_err(err)?;
    let mut ctrl = Control {
        socket: BufReader::new(socket),
        ctx,
    };
    Control::expect(ctrl.reply()?, &[220])?;
    let user = ctrl.cmd("USER", &a.ftp_user)?;
    if user.0 == 331 {
        Control::expect(ctrl.cmd("PASS", &a.ftp_pass)?, &[230])?;
    } else {
        Control::expect(user, &[230])?;
    }
    Control::expect(ctrl.cmd("TYPE", "I")?, &[200])?;
    if a.ftp_dir.starts_with('/') {
        Control::expect(ctrl.cmd("CWD", "/")?, &[250])?;
    }
    for component in a.ftp_dir.split('/').filter(|s| !s.is_empty() && *s != ".") {
        if component == ".." {
            return Err("FTP directory contains a parent component".into());
        }
        if ctrl.cmd("CWD", component)?.0 != 250 {
            let mkdir = ctrl.cmd("MKD", component)?;
            let cwd = ctrl.cmd("CWD", component)?;
            if cwd.0 != 250 {
                Control::expect(mkdir, &[250, 257])?;
                Control::expect(cwd, &[250])?;
            }
        }
    }
    let mut data = ctrl.connect_data()?;
    Control::expect(ctrl.cmd("STOR", name)?, &[125, 150])?;
    copy(src, &mut data, ctx)?;
    drop(data);
    Control::expect(ctrl.reply()?, &[226, 250])?;
    Ok(())
}
fn scp(src: Source, name: &str, ctx: &UploadCtx) -> R<()> {
    let a = ctx.accounts;
    let host = required(&a.sftp_host, "SFTP hostname")?;
    let user = required(&a.sftp_user, "SFTP username")?;
    let safe = |s: &str| {
        !s.starts_with('-')
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    };
    let host = if let Ok(IpAddr::V6(ip)) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        format!("[{ip}]")
    } else if safe(host) {
        host.into()
    } else {
        return Err("Invalid SFTP hostname".into());
    };
    if !safe(user) {
        return Err("Invalid SFTP username".into());
    }
    if a.sftp_dir.chars().any(char::is_control) {
        return Err("Invalid SFTP directory".into());
    }
    let port = port(&a.sftp_port)?.to_string();
    let mut staged = None;
    let path = match src {
        Source::File(p) => std::path::absolute(p).map_err(err)?,
        Source::Text(_) => {
            let (temp, mut file) = temporary(&crate::paths::temp_dir())?;
            let Source::Text(text) = src else {
                unreachable!()
            };
            file.write_all(text.as_bytes()).map_err(err)?;
            drop(file);
            let path = temp.0.clone();
            staged = Some(temp);
            path
        }
    };
    let dir = a.sftp_dir.trim_end_matches('/');
    let remote = if a.sftp_dir.is_empty() {
        name.into()
    } else {
        format!("{dir}/{name}")
    };
    let system = std::env::var_os("SystemRoot").ok_or("Windows SystemRoot is missing")?;
    let mut cmd = Command::new(PathBuf::from(system).join("System32/OpenSSH/scp.exe"));
    cmd.args(["-s", "-B", "-o", "StrictHostKeyChecking=yes", "-P", &port]);
    if !a.sftp_key.is_empty() {
        cmd.arg("-i").arg(&a.sftp_key);
    }
    let total = path.metadata().map_err(err)?.len();
    ctx.check()?;
    (ctx.progress)(0, total);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .arg("--")
        .arg(path)
        .arg(format!("{user}@{host}:{remote}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Cannot start Windows OpenSSH scp.exe: {e}"))?;
    let mut stderr = child.stderr.take().ok_or("Cannot read scp diagnostics")?;
    let diagnostics = std::thread::spawn(move || {
        let mut saved = Vec::new();
        let _ = (&mut stderr).take(4096).read_to_end(&mut saved);
        let _ = std::io::copy(&mut stderr, &mut std::io::sink());
        String::from_utf8_lossy(&saved).into_owned()
    });
    let started = Instant::now();
    let status = loop {
        if ctx.cancel.load(Ordering::Acquire) || started.elapsed() > ctx.timeout() {
            let _ = child.kill();
            let _ = child.wait();
            break Err(if ctx.cancel.load(Ordering::Acquire) {
                "Cancelled"
            } else {
                "SFTP upload timed out"
            }
            .to_owned());
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(err(e));
            }
        }
    };
    drop(staged);
    let diagnostic = diagnostics.join().unwrap_or_default();
    if !status?.success() {
        return Err(format!("SFTP upload failed: {}", snippet(&diagnostic)));
    }
    ctx.check()?;
    (ctx.progress)(total, total);
    Ok(())
}
