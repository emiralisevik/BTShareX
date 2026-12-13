//! Translations. UI strings are written in English and wrapped in `t("...")`;
//! language files (`lang/<code>.json`, embedded at compile time) map English → translated.
//! Missing entries fall back to English, so a partial translation never breaks the UI.
//! Right-to-left languages are pre-shaped (Arabic joining forms) and reordered to
//! visual order once at load time, because egui lays text out left-to-right.

use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::OnceLock;

pub struct Lang {
    pub code: &'static str,
    pub name: &'static str,
    pub rtl: bool,
    data: &'static str,
    translations: OnceLock<HashMap<String, String>>,
}

macro_rules! langs {
    ($(($code:expr, $name:expr, $rtl:expr)),* $(,)?) => {
        static LANGS: [Lang; [$($code),*].len()] = [$(Lang {
            code: $code,
            name: $name,
            rtl: $rtl,
            data: include_str!(concat!("../lang/", $code, ".json")),
            translations: OnceLock::new(),
        }),*];
        pub static LANGUAGES: &[Lang] = &LANGS;
    };
}

langs!(
    ("en", "English", false),
    ("de", "Deutsch (German)", false),
    ("tr", "Türkçe (Turkish)", false),
    ("ar", "العربية (Arabic)", true),
    ("he", "עברית (Hebrew)", true),
    ("zh-CN", "简体中文 (Simplified Chinese)", false),
    ("zh-TW", "繁體中文 (Traditional Chinese)", false),
    ("ja", "日本語 (Japanese)", false),
    ("ko", "한국어 (Korean)", false),
    ("fr", "Français (French)", false),
    ("es", "Español (Spanish)", false),
    ("it", "Italiano (Italian)", false),
    ("pt-BR", "Português do Brasil (Portuguese, Brazil)", false),
    ("pt-PT", "Português (Portuguese)", false),
    ("ru", "Русский (Russian)", false),
    ("uk", "Українська (Ukrainian)", false),
    ("pl", "Polski (Polish)", false),
    ("nl", "Nederlands (Dutch)", false),
    ("vi", "Tiếng Việt (Vietnamese)", false),
    ("id", "Bahasa Indonesia (Indonesian)", false),
    ("hu", "Magyar (Hungarian)", false),
    ("ro", "Română (Romanian)", false),
    ("fa", "فارسی (Persian)", true),
    ("hi", "हिन्दी (Hindi)", false),
    ("lol", "LOLCAT (Kitteh Speek)", false),
);

static CURRENT: RwLock<Option<&'static Lang>> = RwLock::new(None);

/// Translates an English UI string into the current language.
pub fn t(s: &'static str) -> &'static str {
    let active = *CURRENT.read();
    active
        .and_then(|lang| lang.translations.get())
        .and_then(|map| map.get(s))
        .map_or(s, String::as_str)
}

/// Translate + format with `{0}`, `{1}` placeholders.
pub fn tf(s: &'static str, args: &[&str]) -> String {
    let mut out = t(s).to_string();
    for (i, a) in args.iter().enumerate() {
        out = out.replace(&format!("{{{i}}}"), a);
    }
    out
}

pub fn current() -> &'static str {
    CURRENT.read().map_or("en", |lang| lang.code)
}

pub fn lang(code: &str) -> Option<&'static Lang> {
    LANGUAGES.iter().find(|l| l.code.eq_ignore_ascii_case(code))
}

/// Detects the Windows UI language ("auto").
pub fn system_language() -> &'static str {
    let loc = sys_locale();
    let l = loc.to_ascii_lowercase();
    let pick = |c: &'static str| -> &'static str { c };
    if l.starts_with("zh") {
        return if l.contains("tw") || l.contains("hk") || l.contains("hant") { pick("zh-TW") } else { pick("zh-CN") };
    }
    if l.starts_with("pt") {
        return if l.contains("br") { "pt-BR" } else { "pt-PT" };
    }
    let prefix = l.split(['-', '_']).next().unwrap_or("en");
    LANGUAGES.iter().find(|x| x.code.eq_ignore_ascii_case(prefix)).map(|x| x.code).unwrap_or("en")
}

fn sys_locale() -> String {
    use windows::Win32::Globalization::GetUserDefaultLocaleName;
    let mut buf = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(&mut buf) };
    if n > 1 {
        String::from_utf16_lossy(&buf[..(n - 1) as usize])
    } else {
        "en-US".into()
    }
}

/// Activates a language ("auto" = system). Returns the code actually used.
pub fn set_language(code: &str) -> &'static str {
    let code = if code.is_empty() || code == "auto" { system_language() } else { code };
    let Some(l) = lang(code) else { return set_language("en") };
    if l.code != "en" {
        l.translations.get_or_init(|| {
            let mut map = serde_json::from_str::<HashMap<String, String>>(l.data).unwrap_or_default();
            map.retain(|_, value| !value.trim().is_empty());
            if l.rtl {
                for value in map.values_mut() {
                    *value = visual_order(value, l.code != "he");
                }
            }
            map
        });
    }
    *CURRENT.write() = Some(l);
    l.code
}

/// Fonts needed to display a language (loaded lazily from Windows' font folder).
pub fn extra_fonts(code: &str) -> &'static [(&'static str, u32)] {
    match code {
        "zh-CN" => &[("msyh.ttc", 0), ("simsun.ttc", 0)],
        "zh-TW" => &[("msjh.ttc", 0), ("mingliu.ttc", 0)],
        "ja" => &[("YuGothM.ttc", 0), ("meiryo.ttc", 0), ("msgothic.ttc", 0)],
        "ko" => &[("malgun.ttf", 0), ("gulim.ttc", 0)],
        "hi" => &[("Nirmala.ttf", 0), ("Nirmala.ttc", 0), ("mangal.ttf", 0)],
        "ar" | "fa" | "he" => &[("segoeui.ttf", 0), ("arial.ttf", 0), ("tahoma.ttf", 0)],
        "ru" | "uk" | "vi" => &[("segoeui.ttf", 0)],
        _ => &[],
    }
}

// ------------------------------------------------------------------ RTL support

/// Converts logical-order RTL text into visual (left-to-right drawable) order, applying
/// Arabic contextual shaping first when `arabic` is set.
pub fn visual_order(s: &str, arabic: bool) -> String {
    s.lines().map(|line| visual_line(line, arabic)).collect::<Vec<_>>().join("\n")
}

fn is_rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

fn visual_line(line: &str, arabic: bool) -> String {
    let shaped: Vec<char> = if arabic { shape_arabic(line) } else { line.chars().collect() };
    // Split into runs: RTL runs and neutral/LTR runs. The whole line is RTL, so the run
    // order is reversed, RTL runs are reversed internally, LTR runs keep their order.
    let mut runs: Vec<(bool, Vec<char>)> = Vec::new();
    for c in shaped {
        let strong_ltr = c.is_ascii_alphanumeric() || (c.is_alphanumeric() && !is_rtl(c));
        let kind = if is_rtl(c) {
            Some(true)
        } else if strong_ltr {
            Some(false)
        } else {
            None
        };
        match (kind, runs.last_mut()) {
            (Some(k), Some((rk, v))) if *rk == k => v.push(c),
            (None, Some((_, v))) => v.push(c),
            (Some(k), _) => runs.push((k, vec![c])),
            (None, None) => runs.push((true, vec![c])),
        }
    }
    // trailing neutrals of an LTR run belong to the RTL context
    let mut out = String::new();
    for (rtl, mut v) in runs.into_iter().rev() {
        if rtl {
            v.reverse();
            for c in v {
                out.push(mirror(c));
            }
        } else {
            let trail: Vec<char> = {
                let mut t = Vec::new();
                while v.last().map(|c| !c.is_alphanumeric()).unwrap_or(false) {
                    t.push(v.pop().unwrap_or(' '));
                }
                t
            };
            for c in trail {
                out.push(mirror(c));
            }
            out.extend(v);
        }
    }
    out
}

fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        _ => c,
    }
}

/// Arabic letters: (isolated, final, initial, medial) presentation forms. 0 = form missing.
fn arabic_forms(c: char) -> Option<[u32; 4]> {
    let f = |a: u32| [a, a + 1, a + 2, a + 3];
    let two = |a: u32| [a, a + 1, 0, 0];
    Some(match c as u32 {
        0x0621 => [0xFE80, 0, 0, 0],
        0x0622 => two(0xFE81),
        0x0623 => two(0xFE83),
        0x0624 => two(0xFE85),
        0x0625 => two(0xFE87),
        0x0626 => f(0xFE89),
        0x0627 => two(0xFE8D),
        0x0628 => f(0xFE8F),
        0x0629 => two(0xFE93),
        0x062A => f(0xFE95),
        0x062B => f(0xFE99),
        0x062C => f(0xFE9D),
        0x062D => f(0xFEA1),
        0x062E => f(0xFEA5),
        0x062F => two(0xFEA9),
        0x0630 => two(0xFEAB),
        0x0631 => two(0xFEAD),
        0x0632 => two(0xFEAF),
        0x0633 => f(0xFEB1),
        0x0634 => f(0xFEB5),
        0x0635 => f(0xFEB9),
        0x0636 => f(0xFEBD),
        0x0637 => f(0xFEC1),
        0x0638 => f(0xFEC5),
        0x0639 => f(0xFEC9),
        0x063A => f(0xFECD),
        0x0641 => f(0xFED1),
        0x0642 => f(0xFED5),
        0x0643 => f(0xFED9),
        0x0644 => f(0xFEDD),
        0x0645 => f(0xFEE1),
        0x0646 => f(0xFEE5),
        0x0647 => f(0xFEE9),
        0x0648 => two(0xFEED),
        0x0649 => two(0xFEEF),
        0x064A => f(0xFEF1),
        // Persian letters
        0x067E => f(0xFB56),
        0x0686 => f(0xFB7A),
        0x0698 => two(0xFB8A),
        0x06A9 => f(0xFB8E),
        0x06AF => f(0xFB92),
        0x06CC => f(0xFBFC),
        _ => return None,
    })
}

fn joins_left(c: char) -> bool {
    // can connect to the following letter (has initial/medial forms)
    arabic_forms(c).map(|f| f[2] != 0).unwrap_or(false) || c == '\u{0640}'
}

fn is_harakat(c: char) -> bool {
    matches!(c as u32, 0x064B..=0x065F | 0x0670)
}

fn shape_arabic(s: &str) -> Vec<char> {
    let chars: Vec<char> = s.chars().collect();
    let prev_letter = |i: usize| (0..i).rev().map(|j| chars[j]).find(|c| !is_harakat(*c));
    let next_letter = |i: usize| chars.iter().skip(i + 1).copied().find(|c| !is_harakat(*c));
    let mut out = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // lam-alef ligatures
        if c == '\u{0644}' {
            if let Some(n) = chars.get(i + 1) {
                let lig = match *n {
                    '\u{0622}' => Some(0xFEF5),
                    '\u{0623}' => Some(0xFEF7),
                    '\u{0625}' => Some(0xFEF9),
                    '\u{0627}' => Some(0xFEFB),
                    _ => None,
                };
                if let Some(base) = lig {
                    let connected = prev_letter(i).map(joins_left).unwrap_or(false);
                    out.push(char::from_u32(base + connected as u32).unwrap_or(c));
                    i += 2;
                    continue;
                }
            }
        }
        if let Some(forms) = arabic_forms(c) {
            let p = prev_letter(i).map(joins_left).unwrap_or(false);
            let n = next_letter(i).map(|x| arabic_forms(x).is_some()).unwrap_or(false) && forms[2] != 0;
            let idx = match (p, n) {
                (true, true) => 3,
                (true, false) => 1,
                (false, true) => 2,
                (false, false) => 0,
            };
            let code = if forms[idx] != 0 { forms[idx] } else if p && forms[1] != 0 { forms[1] } else { forms[0] };
            out.push(char::from_u32(code).unwrap_or(c));
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn rtl_reorders() {
        assert_eq!(super::visual_order("אבג 12", false), "12 גבא");
        assert!(!super::visual_order("مرحبا", true).is_empty());
    }
}
