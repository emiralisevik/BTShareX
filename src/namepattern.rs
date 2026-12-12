//! File name pattern parser, compatible with ShareX's `%` codes:
//! %t %pn %y %yy %mo %mon %mon2 %w %w2 %wy %d %h %mi %s %ms %pm %unix %i %ia %iAa %ib %ix
//! %rn %ra %rna %rx %guid %radjective %ranimal %remoji %rf{path} %width %height %un %uln %cn %n
//! Repeatable random codes accept a count: %ra{10}. Also supports %i{4} zero padding.

use chrono::{Datelike, Local, Timelike};
use rand::Rng;

pub struct NameContext<'a> {
    pub window_title: &'a str,
    pub process_name: &'a str,
    pub width: u32,
    pub height: u32,
    pub auto_increment: u64,
    pub max_title_len: usize,
}

impl Default for NameContext<'_> {
    fn default() -> Self {
        NameContext { window_title: "", process_name: "", width: 0, height: 0, auto_increment: 0, max_title_len: 0 }
    }
}

pub const CODES: &[(&str, &str)] = &[
    ("%t", "Title of active window"),
    ("%pn", "Process name of active window"),
    ("%y", "Current year"),
    ("%yy", "Current year (2 digits)"),
    ("%mo", "Current month"),
    ("%mon", "Current month name"),
    ("%w", "Current week day name"),
    ("%wy", "Week of year"),
    ("%d", "Current day"),
    ("%h", "Current hour"),
    ("%mi", "Current minute"),
    ("%s", "Current second"),
    ("%ms", "Current millisecond"),
    ("%pm", "AM/PM"),
    ("%unix", "Unix timestamp"),
    ("%i", "Auto increment number (%i{4} pads)"),
    ("%ia", "Auto increment alphanumeric"),
    ("%iAa", "Auto increment alphanumeric (case sensitive)"),
    ("%ib", "Auto increment base alphanumeric"),
    ("%ix", "Auto increment hexadecimal"),
    ("%rn", "Random number 0-9 (%rn{5})"),
    ("%ra", "Random alphanumeric char (%ra{10})"),
    ("%rna", "Random non-ambiguous alphanumeric (%rna{8})"),
    ("%rx", "Random hexadecimal (%rx{8})"),
    ("%guid", "Random GUID"),
    ("%radjective", "Random adjective"),
    ("%ranimal", "Random animal"),
    ("%remoji", "Random emoji"),
    ("%rf{path}", "Random line from file"),
    ("%width", "Image width"),
    ("%height", "Image height"),
    ("%un", "User name"),
    ("%uln", "User login name"),
    ("%cn", "Computer name"),
    ("%n", "New line"),
];

const ADJ: &[&str] = &["Able", "Bold", "Brave", "Bright", "Calm", "Clever", "Cool", "Crisp", "Eager", "Fancy", "Fast", "Fierce", "Gentle", "Glad", "Golden", "Grand", "Happy", "Jolly", "Keen", "Kind", "Lively", "Lucky", "Mighty", "Neat", "Noble", "Proud", "Quick", "Quiet", "Rapid", "Shiny", "Silent", "Smart", "Sunny", "Swift", "Tidy", "Vivid", "Warm", "Wise", "Witty", "Zesty"];
const ANIMALS: &[&str] = &["Badger", "Bear", "Beaver", "Bison", "Cat", "Cheetah", "Crane", "Deer", "Dolphin", "Eagle", "Falcon", "Ferret", "Fox", "Gecko", "Hawk", "Heron", "Ibis", "Jaguar", "Koala", "Lemur", "Lion", "Lynx", "Moose", "Otter", "Owl", "Panda", "Parrot", "Penguin", "Puma", "Rabbit", "Raven", "Seal", "Shark", "Sloth", "Swan", "Tiger", "Turtle", "Walrus", "Whale", "Wolf"];
const EMOJI: &[&str] = &["😀", "😎", "🚀", "🌟", "🔥", "🎉", "🍕", "🐱", "🐶", "🌈", "⚡", "🍀", "🎈", "💎", "🦊", "🐼"];
const ALNUM: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
const ALNUM_ALL: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
const NON_AMB: &[u8] = b"23456789abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ";

fn to_base(mut n: u64, digits: &[u8]) -> String {
    let b = digits.len() as u64;
    if n == 0 {
        return (digits[0] as char).to_string();
    }
    let mut v = Vec::new();
    while n > 0 {
        v.push(digits[(n % b) as usize]);
        n /= b;
    }
    v.reverse();
    String::from_utf8(v).unwrap_or_default()
}

/// Parses `{...}` argument right after a code.
fn take_arg(chars: &[char], i: &mut usize) -> Option<String> {
    if chars.get(*i) == Some(&'{') {
        if let Some(end) = chars[*i..].iter().position(|&c| c == '}') {
            let s: String = chars[*i + 1..*i + end].iter().collect();
            *i += end + 1;
            return Some(s);
        }
    }
    None
}

pub fn parse(pattern: &str, ctx: &NameContext) -> String {
    let now = Local::now();
    let mut rng = rand::thread_rng();
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    // longest codes first so %mon2 wins over %mon over %mo
    let mut codes: Vec<&str> = vec![
        "radjective", "ranimal", "remoji", "width", "height", "unix", "guid", "mon2", "mon", "uln", "iAa", "rna", "w2", "wy", "yy", "mo", "mi", "ms", "pm", "pn", "ia", "ib", "ix", "rn", "ra", "rx", "rf", "un", "cn", "t", "y", "w", "d", "h", "s", "i", "n",
    ];
    codes.sort_by_key(|c| std::cmp::Reverse(c.len()));
    while i < chars.len() {
        if chars[i] != '%' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let rest: String = chars[i + 1..].iter().collect();
        let Some(code) = codes.iter().find(|c| rest.starts_with(**c)) else {
            out.push('%');
            i += 1;
            continue;
        };
        i += 1 + code.chars().count();
        let arg = take_arg(&chars, &mut i);
        let count = arg.as_ref().and_then(|a| a.parse::<usize>().ok()).unwrap_or(1).clamp(1, 1000);
        let rand_from = |set: &[u8], n: usize, rng: &mut rand::rngs::ThreadRng| -> String { (0..n).map(|_| set[rng.gen_range(0..set.len())] as char).collect() };
        let s = match *code {
            "t" => {
                let mut t = ctx.window_title.to_string();
                if ctx.max_title_len > 0 && t.chars().count() > ctx.max_title_len {
                    t = t.chars().take(ctx.max_title_len).collect();
                }
                t
            }
            "pn" => {
                if ctx.process_name.is_empty() {
                    "BTShareX".into()
                } else {
                    ctx.process_name.to_string()
                }
            }
            "y" => format!("{}", now.year()),
            "yy" => format!("{:02}", now.year() % 100),
            "mo" => format!("{:02}", now.month()),
            "mon" | "mon2" => now.format("%B").to_string(),
            "w" | "w2" => now.format("%A").to_string(),
            "wy" => format!("{:02}", now.iso_week().week()),
            "d" => format!("{:02}", now.day()),
            "h" => format!("{:02}", now.hour()),
            "mi" => format!("{:02}", now.minute()),
            "s" => format!("{:02}", now.second()),
            "ms" => format!("{:03}", now.timestamp_subsec_millis()),
            "pm" => now.format("%p").to_string(),
            "unix" => now.timestamp().to_string(),
            "i" => {
                let pad = arg.as_ref().and_then(|a| a.parse::<usize>().ok()).unwrap_or(0);
                format!("{:0pad$}", ctx.auto_increment, pad = pad)
            }
            "ia" => to_base(ctx.auto_increment, ALNUM),
            "iAa" => to_base(ctx.auto_increment, ALNUM_ALL),
            "ib" => to_base(ctx.auto_increment, &ALNUM[..arg.as_ref().and_then(|a| a.parse::<usize>().ok()).unwrap_or(36).clamp(2, 36)]),
            "ix" => format!("{:x}", ctx.auto_increment),
            "rn" => rand_from(b"0123456789", count, &mut rng),
            "ra" => rand_from(ALNUM_ALL, count, &mut rng),
            "rna" => rand_from(NON_AMB, count, &mut rng),
            "rx" => rand_from(b"0123456789abcdef", count, &mut rng),
            "guid" => {
                let b: [u8; 16] = rng.gen();
                format!(
                    "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
                    u32::from_be_bytes(b[0..4].try_into().unwrap()),
                    u16::from_be_bytes(b[4..6].try_into().unwrap()),
                    (u16::from_be_bytes(b[6..8].try_into().unwrap()) & 0x0fff) | 0x4000,
                    (u16::from_be_bytes(b[8..10].try_into().unwrap()) & 0x3fff) | 0x8000,
                    u64::from_be_bytes([0, 0, b[10], b[11], b[12], b[13], b[14], b[15]])
                )
            }
            "radjective" => (0..count).map(|_| ADJ[rng.gen_range(0..ADJ.len())]).collect::<Vec<_>>().join(""),
            "ranimal" => (0..count).map(|_| ANIMALS[rng.gen_range(0..ANIMALS.len())]).collect::<Vec<_>>().join(""),
            "remoji" => (0..count).map(|_| EMOJI[rng.gen_range(0..EMOJI.len())]).collect::<Vec<_>>().join(""),
            "rf" => arg
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .map(|s| {
                    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
                    if lines.is_empty() {
                        String::new()
                    } else {
                        lines[rng.gen_range(0..lines.len())].trim().to_string()
                    }
                })
                .unwrap_or_default(),
            "width" => ctx.width.to_string(),
            "height" => ctx.height.to_string(),
            "un" | "uln" => std::env::var("USERNAME").unwrap_or_default(),
            "cn" => std::env::var("COMPUTERNAME").unwrap_or_default(),
            "n" => "\n".into(),
            _ => String::new(),
        };
        out.push_str(&s);
    }
    out
}

/// Pattern used for clipboard / URL formats: $url $shorturl $thumbnailurl $deletionurl $filepath $filename $foldername $folderpath
pub fn format_result(fmt: &str, r: &crate::upload::UploadResult, file: Option<&std::path::Path>) -> String {
    let mut s = fmt.to_string();
    let rep = |s: &mut String, k: &str, v: &str| *s = s.replace(k, v);
    rep(&mut s, "$shorturl", r.short_url.as_deref().unwrap_or(&r.url));
    rep(&mut s, "$thumbnailurl", r.thumbnail_url.as_deref().unwrap_or(""));
    rep(&mut s, "$deletionurl", r.deletion_url.as_deref().unwrap_or(""));
    rep(&mut s, "$url", &r.url);
    if let Some(f) = file {
        rep(&mut s, "$filepath", &f.display().to_string());
        rep(&mut s, "$filename", &f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
        let folder = f.parent().map(|p| p.display().to_string()).unwrap_or_default();
        rep(&mut s, "$folderpath", &folder);
        rep(&mut s, "$foldername", &f.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codes() {
        let ctx = NameContext { process_name: "app", auto_increment: 7, width: 10, height: 20, ..Default::default() };
        assert_eq!(parse("%pn_%i{3}_%widthx%height", &ctx), "app_007_10x20");
        assert_eq!(parse("%ra{12}", &ctx).len(), 12);
        assert_eq!(parse("100%", &ctx), "100%");
    }
}
