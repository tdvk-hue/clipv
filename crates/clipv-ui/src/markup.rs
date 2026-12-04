use gtk::glib;

struct Palette {
    keyword: &'static str,
    string: &'static str,
    comment: &'static str,
    number: &'static str,
    type_name: &'static str,
    key: &'static str,
    highlight_bg: &'static str,
    highlight_fg: &'static str,
}

fn palette(is_dark: bool) -> Palette {
    if is_dark {
        Palette {
            keyword: "#C084FC",
            string: "#86EFAC",
            comment: "#94A3B8",
            number: "#FDBA74",
            type_name: "#7DD3FC",
            key: "#93C5FD",
            highlight_bg: "#2563EB",
            highlight_fg: "#FFFFFF",
        }
    } else {
        Palette {
            keyword: "#7E22CE",
            string: "#15803D",
            comment: "#64748B",
            number: "#C2410C",
            type_name: "#0369A1",
            key: "#1D4ED8",
            highlight_bg: "#DBEAFE",
            highlight_fg: "#1E3A8A",
        }
    }
}

fn push_span(out: &mut String, color: &str, text: &str, italic: bool, bold: bool) {
    let escaped = glib::markup_escape_text(text);
    out.push_str("<span foreground='");
    out.push_str(color);
    out.push('\'');
    if italic {
        out.push_str(" style='italic'");
    }
    if bold {
        out.push_str(" weight='semibold'");
    }
    out.push('>');
    out.push_str(&escaped);
    out.push_str("</span>");
}

fn is_keyword(word: &str) -> bool {
    matches!(
        word,
        "fn" | "pub" | "let" | "mut" | "const" | "static" | "impl" | "struct" | "enum" | "trait"
            | "match" | "if" | "else" | "for" | "while" | "loop" | "in" | "return" | "use"
            | "mod" | "crate" | "self" | "Self" | "async" | "await" | "def" | "class" | "from"
            | "import" | "export" | "function" | "interface" | "type" | "true" | "false" | "null"
            | "None" | "Some" | "Ok" | "Err" | "SELECT" | "FROM" | "WHERE" | "INSERT" | "INTO"
            | "CREATE" | "TABLE" | "AND" | "OR" | "select" | "where"
    )
}

/// Pure-Rust tokenizer producing valid Pango markup for code previews.
pub fn highlight_code_pango(code: &str, language: &str, is_dark: bool) -> String {
    let pal = palette(is_dark);
    let mut out = String::with_capacity(code.len() * 2);
    let is_json = language.eq_ignore_ascii_case("json");
    let is_shell_or_py = matches!(language, "Python" | "Shell" | "TOML");

    for (line_idx, line) in code.lines().enumerate() {
        if line_idx > 0 {
            out.push('\n');
        }
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            // Line comments
            if (i + 1 < chars.len() && chars[i] == '/' && chars[i + 1] == '/')
                || (is_shell_or_py && chars[i] == '#')
                || (language == "SQL" && i + 1 < chars.len() && chars[i] == '-' && chars[i + 1] == '-')
            {
                let rest: String = chars[i..].iter().collect();
                push_span(&mut out, pal.comment, &rest, true, false);
                break;
            }

            // Strings
            if chars[i] == '"' || chars[i] == '\'' || chars[i] == '`' {
                let quote = chars[i];
                let start = i;
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        i += 2;
                        continue;
                    }
                    if chars[i] == quote {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                let s: String = chars[start..i].iter().collect();
                // JSON property keys look crisp in key color
                let mut look = i;
                while look < chars.len() && chars[look].is_whitespace() {
                    look += 1;
                }
                if is_json && quote == '"' && look < chars.len() && chars[look] == ':' {
                    push_span(&mut out, pal.key, &s, false, false);
                } else {
                    push_span(&mut out, pal.string, &s, false, false);
                }
                continue;
            }

            // Numbers
            if chars[i].is_ascii_digit()
                && (i == 0 || (!chars[i - 1].is_alphanumeric() && chars[i - 1] != '_'))
            {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_ascii_hexdigit() || chars[i] == '.' || chars[i] == '_' || chars[i] == 'x')
                {
                    i += 1;
                }
                let s: String = chars[start..i].iter().collect();
                push_span(&mut out, pal.number, &s, false, false);
                continue;
            }

            // Identifiers / keywords / types
            if chars[i].is_alphabetic() || chars[i] == '_' {
                let start = i;
                while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                if is_keyword(&word) {
                    push_span(&mut out, pal.keyword, &word, false, true);
                } else if word.chars().next().is_some_and(|c| c.is_uppercase()) && word.len() > 1 {
                    push_span(&mut out, pal.type_name, &word, false, false);
                } else {
                    out.push_str(&glib::markup_escape_text(&word));
                }
                continue;
            }

            let ch_str = chars[i].to_string();
            out.push_str(&glib::markup_escape_text(&ch_str));
            i += 1;
        }
    }
    out
}

/// Highlights search query tokens inside plain display text using escaped Pango markup.
pub fn highlight_query_pango(text: &str, query: &str, is_dark: bool) -> String {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return glib::markup_escape_text(text).into();
    }

    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        // Fallback safely when case-folding changes byte offsets (rare non-ASCII)
        return glib::markup_escape_text(text).into();
    }

    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for tok in &tokens {
        let mut start = 0;
        while let Some(pos) = lower[start..].find(tok.as_str()) {
            let abs = start + pos;
            let end = abs + tok.len();
            if text.is_char_boundary(abs) && text.is_char_boundary(end) {
                ranges.push((abs, end));
            }
            start = abs + tok.len().max(1);
        }
    }
    if ranges.is_empty() {
        return glib::markup_escape_text(text).into();
    }

    ranges.sort_by_key(|r| r.0);
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for r in ranges {
        if let Some(last) = merged.last_mut() {
            if r.0 <= last.1 {
                last.1 = last.1.max(r.1);
                continue;
            }
        }
        merged.push(r);
    }

    let pal = palette(is_dark);
    let mut out = String::with_capacity(text.len() + 64);
    let mut cursor = 0;
    for (s, e) in merged {
        if s > cursor {
            out.push_str(&glib::markup_escape_text(&text[cursor..s]));
        }
        out.push_str("<span background='");
        out.push_str(pal.highlight_bg);
        out.push_str("' foreground='");
        out.push_str(pal.highlight_fg);
        out.push_str("' weight='semibold'>");
        out.push_str(&glib::markup_escape_text(&text[s..e]));
        out.push_str("</span>");
        cursor = e;
    }
    if cursor < text.len() {
        out.push_str(&glib::markup_escape_text(&text[cursor..]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_rust_and_escapes_xml() {
        let code = "pub fn x<T>() -> i32 { let s = \"a&b\"; // note\n  42 }";
        let m = highlight_code_pango(code, "Rust", true);
        assert!(m.contains("&lt;T&gt;"));
        assert!(m.contains("a&amp;b"));
        assert!(m.contains("#C084FC"));
        assert!(m.contains("#86EFAC"));
        assert!(m.contains("#94A3B8"));
    }

    #[test]
    fn highlights_search_tokens_safely() {
        let m = highlight_query_pango("Sync Felles & Hjemmekino", "felles hjemme", true);
        assert!(m.contains("Felles"));
        assert!(m.contains("Hjemme"));
        assert!(m.contains("&amp;"));
        assert!(m.contains("background='#2563EB'"));
    }
}
