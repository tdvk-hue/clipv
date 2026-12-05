use crate::types::ClipKind;
use regex::Regex;
use std::sync::OnceLock;

/// Strips dangerous control characters (except `\n` and `\t`) and Unicode bidi
/// overrides so untrusted clipboard text renders safely and cleanly.
pub fn sanitize_display(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let code = ch as u32;
        if (code < 0x20 && ch != '\n' && ch != '\t')
            || code == 0x7F
            || (0x202A..=0x202E).contains(&code)
            || (0x2066..=0x2069).contains(&code)
        {
            continue;
        }
        if ch == '\r' {
            continue;
        }
        out.push(ch);
    }
    out
}

pub fn make_preview(text: &str, max_chars: usize) -> String {
    let clean = sanitize_display(text);
    let trimmed = clean.trim();
    let mut out = String::new();
    for (idx, ch) in trimmed.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

/// Extracts `(width, height)` from PNG, JPEG, GIF, WebP, or BMP headers in pure Rust.
pub fn image_dimensions(mime: &str, bytes: &[u8]) -> (u32, u32) {
    // PNG: 8-byte signature + IHDR chunk (width at 16..20, height at 20..24)
    if bytes.len() >= 24 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (w, h);
    }
    // GIF87a / GIF89a: width LE at 6..8, height LE at 8..10
    if bytes.len() >= 10 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        let w = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
        let h = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
        return (w, h);
    }
    // BMP: 'BM', width LE i32 at 18..22, height LE i32 at 22..26
    if bytes.len() >= 26 && &bytes[0..2] == b"BM" {
        let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]).unsigned_abs();
        let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs();
        return (w, h);
    }
    // WebP: RIFF....WEBP
    if bytes.len() >= 30 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        if &bytes[12..16] == b"VP8X" && bytes.len() >= 30 {
            let w = 1 + (bytes[24] as u32 | ((bytes[25] as u32) << 8) | ((bytes[26] as u32) << 16));
            let h = 1 + (bytes[27] as u32 | ((bytes[28] as u32) << 8) | ((bytes[29] as u32) << 16));
            return (w, h);
        }
        if &bytes[12..16] == b"VP8 " && bytes.len() >= 30 {
            let w = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as u32;
            let h = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as u32;
            return (w, h);
        }
        if &bytes[12..16] == b"VP8L" && bytes.len() >= 25 {
            let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
            let w = (bits & 0x3FFF) + 1;
            let h = ((bits >> 14) & 0x3FFF) + 1;
            return (w, h);
        }
    }
    // JPEG: scan SOF0..SOF3 / SOF5..SOF7 / SOF9..SOF11 / SOF13..SOF15
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2;
        while i + 3 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            while i < bytes.len() && bytes[i] == 0xFF {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let marker = bytes[i];
            i += 1;
            if marker == 0xD9 || marker == 0xDA {
                break;
            }
            if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
                continue;
            }
            if i + 2 > bytes.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
            if seg_len < 2 || i + seg_len > bytes.len() {
                break;
            }
            let is_sof = matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            );
            if is_sof && seg_len >= 7 {
                let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
                let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                return (w, h);
            }
            i += seg_len;
        }
    }
    let _ = mime;
    (0, 0)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn parse_file_uris(mime: &str, text: &str) -> Option<Vec<String>> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut paths = Vec::new();
    let uri_mime = mime.eq_ignore_ascii_case("text/uri-list")
        || mime.eq_ignore_ascii_case("x-special/gnome-copied-files");
    for line in trimmed.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if l == "copy" || l == "cut" {
            if uri_mime {
                continue;
            } else {
                return None;
            }
        }
        if let Some(rest) = l.strip_prefix("file://") {
            let path = if let Some(stripped) = rest.strip_prefix("localhost") {
                stripped
            } else {
                rest
            };
            if path.starts_with('/') {
                let decoded = sanitize_display(&percent_decode(path)).replace(['\n', '\r'], "");
                if !decoded.is_empty() {
                    paths.push(decoded);
                }
            } else {
                return None;
            }
        } else if uri_mime && l.starts_with('/') {
            let cleaned = sanitize_display(l).replace(['\n', '\r'], "");
            if !cleaned.is_empty() {
                paths.push(cleaned);
            }
        } else {
            return None;
        }
    }
    if paths.is_empty() { None } else { Some(paths) }
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (u16, u8, u8) {
    let rf = r as f64 / 255.0;
    let gf = g as f64 / 255.0;
    let bf = b as f64 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let d = max - min;
    let l = (max + min) / 2.0;
    let (h, s) = if d < 1e-9 {
        (0.0, 0.0)
    } else {
        let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
        let mut h = if (max - rf).abs() < 1e-9 {
            (gf - bf) / d + if gf < bf { 6.0 } else { 0.0 }
        } else if (max - gf).abs() < 1e-9 {
            (bf - rf) / d + 2.0
        } else {
            (rf - gf) / d + 4.0
        };
        h *= 60.0;
        (h, s)
    };
    (h.round() as u16 % 360, (s * 100.0).round() as u8, (l * 100.0).round() as u8)
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (u8, u8, u8) {
    let h = ((h % 360.0) + 360.0) % 360.0;
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    (
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

fn build_color(r: u8, g: u8, b: u8, a: u8) -> ClipKind {
    let hex = if a == 255 {
        format!("#{r:02X}{g:02X}{b:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    };
    let rgb = if a == 255 {
        format!("rgb({r}, {g}, {b})")
    } else {
        format!("rgba({r}, {g}, {b}, {:.2})", a as f64 / 255.0)
    };
    let (h, s, l) = rgb_to_hsl(r, g, b);
    let hsl = if a == 255 {
        format!("hsl({h}, {s}%, {l}%)")
    } else {
        format!("hsla({h}, {s}%, {l}%, {:.2})", a as f64 / 255.0)
    };
    ClipKind::Color { r, g, b, a, hex, rgb, hsl }
}

pub fn parse_color(input: &str) -> Option<ClipKind> {
    let s = input.trim();
    if s.is_empty() || s.contains('\n') || s.len() > 48 {
        return None;
    }

    if let Some(hex) = s.strip_prefix('#') {
        let bytes = hex.as_bytes();
        if !bytes.iter().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let d = |idx: usize| hex_val(bytes[idx]).unwrap();
        let (r, g, b, a) = match bytes.len() {
            3 => (d(0) * 17, d(1) * 17, d(2) * 17, 255),
            4 => (d(0) * 17, d(1) * 17, d(2) * 17, d(3) * 17),
            6 => ((d(0) << 4) | d(1), (d(2) << 4) | d(3), (d(4) << 4) | d(5), 255),
            8 => ((d(0) << 4) | d(1), (d(2) << 4) | d(3), (d(4) << 4) | d(5), (d(6) << 4) | d(7)),
            _ => return None,
        };
        return Some(build_color(r, g, b, a));
    }

    static RGB_RE: OnceLock<Regex> = OnceLock::new();
    let rgb_re = RGB_RE.get_or_init(|| {
        Regex::new(r"(?i)^rgba?\(\s*(\d{1,3})\s*,\s*(\d{1,3})\s*,\s*(\d{1,3})(?:\s*,\s*([0-9]*\.?[0-9]+%?))?\s*\)$").unwrap()
    });
    if let Some(c) = rgb_re.captures(s) {
        let r: u16 = c[1].parse().ok()?;
        let g: u16 = c[2].parse().ok()?;
        let b: u16 = c[3].parse().ok()?;
        if r > 255 || g > 255 || b > 255 {
            return None;
        }
        let a = match c.get(4) {
            None => 255,
            Some(m) => parse_alpha(m.as_str())?,
        };
        return Some(build_color(r as u8, g as u8, b as u8, a));
    }

    static HSL_RE: OnceLock<Regex> = OnceLock::new();
    let hsl_re = HSL_RE.get_or_init(|| {
        Regex::new(r"(?i)^hsla?\(\s*(-?[0-9]*\.?[0-9]+)(?:deg)?\s*,\s*([0-9]*\.?[0-9]+)%\s*,\s*([0-9]*\.?[0-9]+)%(?:\s*,\s*([0-9]*\.?[0-9]+%?))?\s*\)$").unwrap()
    });
    if let Some(c) = hsl_re.captures(s) {
        let h: f64 = c[1].parse().ok()?;
        let sat: f64 = c[2].parse::<f64>().ok()? / 100.0;
        let lig: f64 = c[3].parse::<f64>().ok()? / 100.0;
        if !(0.0..=1.0).contains(&sat) || !(0.0..=1.0).contains(&lig) {
            return None;
        }
        let a = match c.get(4) {
            None => 255,
            Some(m) => parse_alpha(m.as_str())?,
        };
        let (r, g, b) = hsl_to_rgb(h, sat, lig);
        return Some(build_color(r, g, b, a));
    }

    None
}

fn parse_alpha(s: &str) -> Option<u8> {
    let f = if let Some(pct) = s.strip_suffix('%') {
        pct.parse::<f64>().ok()? / 100.0
    } else {
        s.parse::<f64>().ok()?
    };
    if !(0.0..=1.0).contains(&f) {
        return None;
    }
    Some((f * 255.0).round() as u8)
}

pub fn parse_character(input: &str) -> Option<ClipKind> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.contains('\n') {
        return None;
    }
    let count = trimmed.chars().count();
    if count == 0 || count > 4 {
        return None;
    }
    // Single ASCII letter/digit is usually just normal text; classify non-ASCII
    // characters/emoji or single punctuation/symbols as Character.
    let first = trimmed.chars().next()?;
    let is_special = trimmed.chars().any(|c| !c.is_ascii()) || (count == 1 && !first.is_ascii_alphanumeric());
    if !is_special {
        return None;
    }
    let codepoint = trimmed
        .chars()
        .map(|c| format!("U+{:04X}", c as u32))
        .collect::<Vec<_>>()
        .join(" ");
    Some(ClipKind::Character { codepoint })
}

pub fn parse_link(input: &str) -> Option<ClipKind> {
    let s = input.trim();
    if s.contains('\n') || s.contains(char::is_whitespace) || s.len() > 2048 {
        return None;
    }
    let rest = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))?;
    // Browsers read `\\` as `/` in web addresses, so it ends the host too.
    let (authority, path) = match rest.find(['/', '?', '#', '\\']) {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let host = authority.split('@').next_back().unwrap_or(authority);
    let domain = host.split(':').next().unwrap_or(host);
    if domain.is_empty() || (!domain.contains('.') && !domain.eq_ignore_ascii_case("localhost")) {
        return None;
    }
    Some(ClipKind::Link {
        domain: domain.trim_start_matches("www.").to_string(),
        path: if path.is_empty() { "/".into() } else { path.to_string() },
    })
}

pub fn detect_code(input: &str) -> Option<ClipKind> {
    let trimmed = input.trim();
    if trimmed.len() < 8 {
        return None;
    }
    let lines = trimmed.lines().count();

    // JSON object/array check
    if (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'))
    {
        if serde_json::from_str::<serde_json::Value>(trimmed).is_ok() {
            return Some(ClipKind::Code {
                language: "JSON".into(),
                lines,
            });
        }
    }

    // HTML / XML
    if trimmed.starts_with("<!DOCTYPE") || trimmed.starts_with("<html") || (trimmed.starts_with('<') && trimmed.ends_with('>') && trimmed.contains("</")) {
        return Some(ClipKind::Code {
            language: "HTML".into(),
            lines,
        });
    }

    if lines < 2 && !trimmed.contains("->") && !trimmed.contains("=>") && !trimmed.ends_with(';') {
        return None;
    }

    let score = |markers: &[&str]| -> usize { markers.iter().filter(|m| trimmed.contains(**m)).count() };

    if trimmed.starts_with("#!/") || score(&["systemctl ", "grep ", "chmod ", "export ", "sudo ", "fi\n", "done\n"]) >= 2 {
        return Some(ClipKind::Code { language: "Shell".into(), lines });
    }
    if score(&["fn ", "let mut ", "impl ", "pub fn ", "use std::", "match ", "-> "]) >= 2 {
        return Some(ClipKind::Code { language: "Rust".into(), lines });
    }
    if score(&["def ", "import ", "from ", "elif ", "self.", "__init__"]) >= 2 {
        return Some(ClipKind::Code { language: "Python".into(), lines });
    }
    if score(&["const ", "function ", "export ", "import ", "=> ", "interface ", "async "]) >= 2 {
        return Some(ClipKind::Code { language: "JS/TS".into(), lines });
    }
    // Lowercase "select … from" is common in ordinary sentences, so lowercase
    // SQL needs a third keyword before it counts as code.
    if score(&["SELECT ", "FROM ", "WHERE ", "INSERT INTO", "CREATE TABLE"]) >= 2
        || score(&["select ", "from ", "where ", "join ", "group by ", "order by ", "insert into", "create table"]) >= 3
    {
        return Some(ClipKind::Code { language: "SQL".into(), lines });
    }
    if score(&["[package]", "[dependencies]", "edition = "]) >= 2 {
        return Some(ClipKind::Code { language: "TOML".into(), lines });
    }
    if score(&["#include ", "std::", "int main(", "nullptr"]) >= 2 {
        return Some(ClipKind::Code { language: "C/C++".into(), lines });
    }
    if lines >= 2 && trimmed.contains('{') && trimmed.contains('}') && trimmed.contains(':') && trimmed.contains(';') {
        return Some(ClipKind::Code { language: "CSS".into(), lines });
    }
    None
}

pub fn classify_text(mime: &str, text: &str) -> (ClipKind, String) {
    let clean = sanitize_display(text);
    if let Some(paths) = parse_file_uris(mime, &clean) {
        let count = paths.len();
        let preview = paths
            .iter()
            .filter_map(|p| std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect::<Vec<_>>()
            .join(", ");
        let preview = if preview.is_empty() { make_preview(&clean, 140) } else { preview };
        return (ClipKind::File { paths, count }, preview);
    }
    if let Some(color) = parse_color(&clean) {
        let preview = match &color {
            ClipKind::Color { hex, .. } => hex.clone(),
            _ => make_preview(&clean, 64),
        };
        return (color, preview);
    }
    if let Some(ch) = parse_character(&clean) {
        return (ch, clean.trim().to_string());
    }
    if let Some(link) = parse_link(&clean) {
        return (link, make_preview(&clean, 240));
    }
    if let Some(code) = detect_code(&clean) {
        return (code, make_preview(&clean, 320));
    }
    let trimmed = clean.trim();
    let chars = trimmed.chars().count();
    let words = trimmed.split_whitespace().count();
    let lines = trimmed.lines().count().max(1);
    (ClipKind::Text { chars, words, lines }, make_preview(&clean, 320))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_all_seven_kinds() {
        assert!(matches!(
            classify_text("text/uri-list", "file:///home/thomas/test%20file.txt").0,
            ClipKind::File { count: 1, .. }
        ));
        assert!(matches!(
            classify_text("text/plain", "#3B82F6").0,
            ClipKind::Color { r: 59, g: 130, b: 246, a: 255, .. }
        ));
        assert!(matches!(
            classify_text("text/plain", "hsl(217, 91%, 60%)").0,
            ClipKind::Color { .. }
        ));
        assert!(matches!(
            classify_text("text/plain", "🚀").0,
            ClipKind::Character { .. }
        ));
        assert!(matches!(
            classify_text("text/plain", "https://github.com/boerdereinar/copyous").0,
            ClipKind::Link { ref domain, .. } if domain == "github.com"
        ));
        assert!(matches!(
            classify_text("text/plain", "fn main() {\n    let mut x = 1;\n}").0,
            ClipKind::Code { ref language, .. } if language == "Rust"
        ));
        assert!(matches!(
            classify_text("text/plain", "Hello world from ClipV").0,
            ClipKind::Text { words: 4, .. }
        ));
        // Ordinary prose that happens to contain "select" and "from" stays text
        assert!(matches!(
            classify_text("text/plain", "Please select one from the list.\nThanks!").0,
            ClipKind::Text { .. }
        ));
        assert!(matches!(
            classify_text("text/plain", "select id, name\nfrom users\nwhere id = 1").0,
            ClipKind::Code { ref language, .. } if language == "SQL"
        ));
    }

    #[test]
    fn parses_png_and_gif_dimensions() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&[0, 0, 0, 13]);
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&1920u32.to_be_bytes());
        png.extend_from_slice(&1080u32.to_be_bytes());
        assert_eq!(image_dimensions("image/png", &png), (1920, 1080));

        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&640u16.to_le_bytes());
        gif.extend_from_slice(&480u16.to_le_bytes());
        assert_eq!(image_dimensions("image/gif", &gif), (640, 480));
    }

    #[test]
    fn sanitizes_bidi_and_control_chars() {
        let dirty = "hello\x00\u{202E}world\x07\nline2";
        assert_eq!(sanitize_display(dirty), "helloworld\nline2");
    }

    #[test]
    fn qa_file_uri_percent_decode_must_not_reintroduce_bidi_or_nul() {
        let (kind, preview) = classify_text("text/uri-list", "file:///tmp/invoice_%E2%80%AEgpj.exe%00");
        assert!(!preview.contains('\u{202E}') && !preview.contains('\0'), "preview retained decoded bidi/NUL: {preview:?}");
        if let ClipKind::File { paths, .. } = kind {
            assert!(!paths[0].contains('\u{202E}') && !paths[0].contains('\0'), "path retained decoded bidi/NUL: {:?}", paths);
        } else {
            panic!("expected File kind");
        }
    }
}
