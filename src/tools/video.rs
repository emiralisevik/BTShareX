use super::*;
use image::{imageops, Rgba, RgbaImage};
use std::{
    io::{BufRead, BufReader},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};

fn command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.creation_flags(0x08000000)
        .args(["-hide_banner", "-nostdin"]);
    cmd
}
fn duration(exe: &Path, input: &Path) -> Res<f64> {
    let out = command(exe).arg("-i").arg(input).output().map_err(err)?;
    let log = String::from_utf8_lossy(&out.stderr);
    let re = regex::Regex::new(r"Duration:\s*(\d+):(\d+):(\d+(?:\.\d+)?)").map_err(err)?;
    let cap = re
        .captures(&log)
        .ok_or_else(|| format!("Could not read duration\n{}", log.trim()))?;
    let value = |i: usize| cap[i].parse::<f64>().map_err(err);
    let seconds = value(1)? * 3600. + value(2)? * 60. + value(3)?;
    if seconds <= 0. || !seconds.is_finite() {
        return Err("Media has no measurable duration".into());
    }
    Ok(seconds)
}
fn ffmpeg() -> Res<PathBuf> {
    crate::paths::find_ffmpeg("")
        .ok_or_else(|| "FFmpeg is missing. Install ffmpeg.exe or add it to PATH.".into())
}
fn stamp(seconds: f64) -> String {
    let ms = (seconds * 1000.).round() as u64;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}
// A small bitmap font keeps contact sheets independent of installed fonts and FFmpeg filters.
fn caption(img: &mut RgbaImage, x: u32, y: u32, text: &str) {
    const DIGITS: [[u8; 5]; 12] = [
        [7, 5, 5, 5, 7],
        [2, 6, 2, 2, 7],
        [7, 1, 7, 4, 7],
        [7, 1, 7, 1, 7],
        [5, 5, 7, 1, 1],
        [7, 4, 7, 1, 7],
        [7, 4, 7, 5, 7],
        [7, 1, 1, 1, 1],
        [7, 5, 7, 5, 7],
        [7, 5, 7, 1, 7],
        [0, 2, 0, 2, 0],
        [0, 0, 0, 0, 2],
    ];
    for (i, c) in text.bytes().enumerate() {
        let index = match c {
            b'0'..=b'9' => (c - b'0') as usize,
            b':' => 10,
            _ => 11,
        };
        for (r, &bits) in DIGITS[index].iter().enumerate() {
            for col in 0..3 {
                if bits & (4 >> col) != 0 {
                    for dx in 0..2 {
                        for dy in 0..2 {
                            img.put_pixel(
                                x + i as u32 * 8 + col * 2 + dx,
                                y + r as u32 * 2 + dy,
                                Rgba([240, 240, 240, 255]),
                            );
                        }
                    }
                }
            }
        }
    }
}
fn extract_frame(exe: &Path, input: &Path, s: f64) -> Res<RgbaImage> {
    const SCALE: &str = "scale=320:180:force_original_aspect_ratio=decrease";
    // A seek into the display interval of the final frame can produce an empty
    // stream. In that case select the last decoded frame preceding the seek.
    for previous in [false, true] {
        let mut cmd = command(exe);
        cmd.args(["-v", "error", "-ss", &format!("{s:.6}")]);
        if previous {
            cmd.arg("-noaccurate_seek");
        }
        let filter = if previous {
            format!("trim=end=0.000001,{SCALE},reverse")
        } else {
            SCALE.to_owned()
        };
        let out = cmd
            .arg("-i")
            .arg(input)
            .args([
                "-map",
                "0:v:0",
                "-frames:v",
                "1",
                "-vf",
                &filter,
                "-f",
                "image2pipe",
                "-c:v",
                "png",
                "pipe:1",
            ])
            .output()
            .map_err(err)?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into());
        }
        if !out.stdout.is_empty() {
            return Ok(image::load_from_memory(&out.stdout)
                .map_err(err)?
                .into_rgba8());
        }
    }
    Err("No video frame at this timestamp".into())
}
fn thumbnails(
    input: &Path,
    dest: &Path,
    count: u32,
    columns: u32,
    combined: bool,
    p: Progress,
) -> Res<String> {
    let exe = ffmpeg()?;
    let secs = duration(&exe, input)?;
    if dest.as_os_str().is_empty() {
        return Err("Choose an output folder".into());
    }
    std::fs::create_dir_all(dest).map_err(err)?;
    let stem = input.file_stem().unwrap_or_default().to_string_lossy();
    let count = count.clamp(1, 256);
    let cols = columns.clamp(1, count);
    let (w, h) = (320, 180);
    let cell_h = h + 22;
    let mut sheet = combined.then(|| {
        RgbaImage::from_pixel(
            cols * w,
            count.div_ceil(cols) * cell_h,
            Rgba([30, 33, 38, 255]),
        )
    });
    for i in 0..count {
        let s = secs * (i as f64 + 0.5) / count as f64;
        let label = stamp(s);
        p.set(
            i as f32 / count as f32,
            format!("Frame {} of {count} · {label}", i + 1),
        );
        let img = extract_frame(&exe, input, s).map_err(|e| format!("Frame at {label}: {e}"))?;
        if let Some(sheet) = sheet.as_mut() {
            let x = i % cols * w;
            let y = i / cols * cell_h;
            imageops::overlay(
                sheet,
                &img,
                i64::from(x + (w - img.width()) / 2),
                i64::from(y + (h - img.height()) / 2),
            );
            caption(sheet, x + 6, y + h + 5, &label);
        } else {
            save_png(
                &img,
                &dest.join(format!(
                    "{stem}-{:03}-{}.png",
                    i + 1,
                    label.replace(':', "-")
                )),
            )?;
        }
    }
    if let Some(img) = sheet {
        let path = dest.join(format!("{stem}-sheet.png"));
        save_png(&img, &path)?;
        Ok(format!("Saved {}", path.display()))
    } else {
        Ok(format!("Saved {count} thumbnails in {}", dest.display()))
    }
}
#[derive(Default)]
pub struct VideoThumbnailerTool {
    input: String,
    folder: String,
    job: Job<String>,
    result: String,
}
impl VideoThumbnailerTool {
    pub fn ui(&mut self, ui: &mut egui::Ui, c: &mut ToolSettings) {
        ui.heading("Video thumbnails");
        path_input(ui, "Video file", &mut self.input, Pick::File);
        path_input(ui, "Output folder", &mut self.folder, Pick::Folder);
        ui.group(|ui| {
            ui.add(
                egui::DragValue::new(&mut c.video_thumbs_count)
                    .range(1..=256)
                    .suffix(" frames"),
            );
            ui.checkbox(
                &mut c.video_thumbs_combine,
                "Combine into timestamped contact sheet",
            );
            if c.video_thumbs_combine {
                ui.add(
                    egui::DragValue::new(&mut c.video_thumbs_columns)
                        .range(1..=32)
                        .suffix(" columns"),
                );
            }
        });
        if self.job.button(ui, "Extract frames") {
            let (input, folder) = (PathBuf::from(&self.input), PathBuf::from(&self.folder));
            let (n, col, combine) = (
                c.video_thumbs_count,
                c.video_thumbs_columns,
                c.video_thumbs_combine,
            );
            self.job
                .start(move |p| thumbnails(&input, &folder, n, col, combine, p));
        }
        if let Some(s) = self.job.poll(ui) {
            self.result = s;
        }
        ui.label(&self.result);
    }
}
const PRESETS: [&str; 6] = [
    "MP4 H.264",
    "MP4 H.265",
    "WebM VP9",
    "GIF",
    "MP3 audio",
    "Custom",
];
// Accept quoted filter graphs and paths while preserving ordinary Windows backslashes.
fn custom_args(s: &str) -> Res<Vec<String>> {
    let mut args = vec![];
    let mut token = String::new();
    let mut quote = None;
    let mut started = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == q {
                quote = None
            } else if c == '\\' && chars.peek() == Some(&q) {
                chars.next();
                token.push(q);
            } else {
                token.push(c)
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
            started = true
        } else if c.is_whitespace() {
            if started {
                args.push(std::mem::take(&mut token));
                started = false
            }
        } else {
            token.push(c);
            started = true
        }
    }
    if quote.is_some() {
        return Err("Unclosed quote in custom arguments".into());
    }
    if started {
        args.push(token)
    }
    Ok(args)
}
fn convert(input: &Path, output: &Path, preset: &str, custom: &str, p: Progress) -> Res<String> {
    let exe = ffmpeg()?;
    if !input.is_file() {
        return Err("Choose an input file".into());
    }
    let ext = output
        .extension()
        .and_then(|s| s.to_str())
        .ok_or("Include an extension in the output path")?;
    if output.exists() {
        return Err(format!("Output already exists: {}", output.display()));
    }
    let secs = duration(&exe, input).ok();
    let mut cmd = command(&exe);
    cmd.args([
        "-n",
        "-loglevel",
        "error",
        "-nostats",
        "-progress",
        "pipe:1",
        "-i",
    ])
    .arg(input);
    match preset {
        "MP4 H.264" | "MP4 H.265" => {
            cmd.args([
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                "-c:v",
                if preset == PRESETS[0] {
                    "libx264"
                } else {
                    "libx265"
                },
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-movflags",
                "+faststart",
                "-f",
                "mp4",
            ]);
        }
        "WebM VP9" => {
            cmd.args([
                "-c:v",
                "libvpx-vp9",
                "-crf",
                "32",
                "-b:v",
                "0",
                "-c:a",
                "libopus",
                "-f",
                "webm",
            ]);
        }
        "GIF" => {
            cmd.args([
                "-filter_complex",
                "[0:v]fps=12,split[a][b];[a]palettegen[p];[b][p]paletteuse",
                "-an",
                "-f",
                "gif",
            ]);
        }
        "MP3 audio" => {
            cmd.args(["-vn", "-c:a", "libmp3lame", "-q:a", "2", "-f", "mp3"]);
        }
        "Custom" => {
            cmd.args(custom_args(custom)?);
        }
        _ => return Err("Unknown video preset".into()),
    }
    let tmp = output.with_file_name(format!(".btsharex-{:016x}.{ext}", rand::random::<u64>()));
    p.set(0., "Starting FFmpeg");
    let mut child = cmd
        .arg(&tmp)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(err)?;
    let stderr = child.stderr.take().ok_or("Missing FFmpeg error stream")?;
    let errors = std::thread::spawn(move || {
        let mut msg = String::new();
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            if msg.len() + line.len() > 16384 {
                msg.clear();
            }
            msg.push_str(&line);
            line.clear();
        }
        msg
    });
    let result = (|| {
        let stdout = child
            .stdout
            .take()
            .ok_or("Missing FFmpeg progress stream")?;
        for line in BufReader::new(stdout).lines() {
            let line = line.map_err(err)?;
            if let Some(t) = line
                .strip_prefix("out_time_us=")
                .and_then(|s| s.parse::<f64>().ok())
            {
                let s = t / 1e6;
                p.set(
                    secs.map_or(0., |d| (s / d) as f32),
                    format!("Encoded {}", stamp(s)),
                );
            }
        }
        Ok::<(), String>(())
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(err);
    let log = errors.join().unwrap_or_default();
    let result = result.and_then(|_| {
        if status?.success() {
            publish(&tmp, output)
        } else {
            Err(format!("FFmpeg failed: {}", log.trim()))
        }
    });
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result?;
    Ok(format!("Saved {}", output.display()))
}
#[derive(Default)]
pub struct VideoConverterTool {
    input: String,
    output: String,
    preset: String,
    job: Job<String>,
    result: String,
}
impl VideoConverterTool {
    pub fn ui(&mut self, ui: &mut egui::Ui, c: &mut ToolSettings) {
        ui.heading("Convert video");
        path_input(ui, "Input file", &mut self.input, Pick::File);
        if self.preset.is_empty() {
            self.preset = PRESETS[0].into();
        }
        choice(ui, "Preset", &mut self.preset, &PRESETS);
        if self.preset == "Custom" {
            ui.label("FFmpeg output arguments");
            ui.text_edit_multiline(&mut c.video_converter_args);
        }
        path_input(ui, "Output file", &mut self.output, Pick::Save);
        if self.job.button(ui, "Convert") {
            let (i, o) = (PathBuf::from(&self.input), PathBuf::from(&self.output));
            let preset = self.preset.clone();
            let args = c.video_converter_args.clone();
            self.job.start(move |p| convert(&i, &o, &preset, &args, p));
        }
        if let Some(s) = self.job.poll(ui) {
            self.result = s;
        }
        ui.label(&self.result);
    }
}
