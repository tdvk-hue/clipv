/// Pure-Rust one-click text transformations for the inline quick-edit sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextTransform {
    TrimWhitespace,
    SingleLine,
    Lowercase,
    Uppercase,
    TitleCase,
    StripUrlTracking,
    FormatJson,
}

impl TextTransform {
    pub fn label(self) -> &'static str {
        match self {
            TextTransform::TrimWhitespace => "Trim",
            TextTransform::SingleLine => "Single line",
            TextTransform::Lowercase => "lowercase",
            TextTransform::Uppercase => "UPPERCASE",
            TextTransform::TitleCase => "Title Case",
            TextTransform::StripUrlTracking => "Clean URL",
            TextTransform::FormatJson => "Format JSON",
        }
    }

    pub fn apply(self, input: &str) -> Option<String> {
        match self {
            TextTransform::TrimWhitespace => {
                let mut out = Vec::new();
                let mut prev_blank = false;
                for line in input.trim().lines() {
                    let t = line.trim_end();
                    if t.is_empty() {
                        if !prev_blank {
                            out.push("");
                        }
                        prev_blank = true;
                    } else {
                        out.push(t);
                        prev_blank = false;
                    }
                }
                Some(out.join("\n"))
            }
            TextTransform::SingleLine => {
                let joined = input
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                Some(joined)
            }
            TextTransform::Lowercase => Some(input.to_lowercase()),
            TextTransform::Uppercase => Some(input.to_uppercase()),
            TextTransform::TitleCase => Some(to_title_case(input)),
            TextTransform::StripUrlTracking => strip_url_tracking(input),
            TextTransform::FormatJson => format_json(input),
        }
    }
}

fn to_title_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut new_word = true;
    for ch in input.chars() {
        if !ch.is_alphanumeric() && ch != '\'' {
            out.push(ch);
            new_word = true;
        } else if new_word {
            for uc in ch.to_uppercase() {
                out.push(uc);
            }
            new_word = false;
        } else {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        }
    }
    out
}

const TRACKING_KEYS: &[&str] = &[
    "fbclid", "gclid", "dclid", "gbraid", "wbraid", "msclkid", "mc_cid", "mc_eid",
    "igshid", "igsh", "si", "ref", "ref_src", "ref_url", "spm", "yclid", "_hsenc", "_hsmi",
];

fn is_tracking_param(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.starts_with("utm_") || TRACKING_KEYS.iter().any(|t| *t == k)
}

pub fn strip_url_tracking(input: &str) -> Option<String> {
    let s = input.trim();
    if s.contains(char::is_whitespace) || !(s.starts_with("http://") || s.starts_with("https://")) {
        return None;
    }
    let (base_and_query, frag) = match s.find('#') {
        Some(idx) => (&s[..idx], Some(&s[idx..])),
        None => (s, None),
    };
    let (base, query) = match base_and_query.find('?') {
        Some(idx) => (&base_and_query[..idx], &base_and_query[idx + 1..]),
        None => return Some(s.to_string()),
    };

    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            if pair.is_empty() {
                return false;
            }
            let key = pair.split('=').next().unwrap_or("");
            !is_tracking_param(key)
        })
        .collect();

    let mut out = String::from(base);
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(f) = frag {
        out.push_str(f);
    }
    Some(out)
}

pub fn format_json(input: &str) -> Option<String> {
    let val: serde_json::Value = serde_json::from_str(input.trim()).ok()?;
    serde_json::to_string_pretty(&val).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transforms_text_cleanly() {
        assert_eq!(
            TextTransform::TrimWhitespace.apply("  hello   \n\n\n  world  ").unwrap(),
            "hello\n\n  world"
        );
        assert_eq!(
            TextTransform::SingleLine.apply("line one\n  line two\tline three").unwrap(),
            "line one line two line three"
        );
        assert_eq!(
            TextTransform::Lowercase.apply("HeLLo").unwrap(),
            "hello"
        );
        assert_eq!(
            TextTransform::Uppercase.apply("HeLLo").unwrap(),
            "HELLO"
        );
        assert_eq!(
            TextTransform::TitleCase.apply("hello world from rust").unwrap(),
            "Hello World From Rust"
        );
    }

    #[test]
    fn strips_url_tracking_params_preserving_real_params_and_fragment() {
        let dirty = "https://example.com/watch?v=abc123&utm_source=x&fbclid=zzz&si=99#t=42";
        assert_eq!(
            TextTransform::StripUrlTracking.apply(dirty).unwrap(),
            "https://example.com/watch?v=abc123#t=42"
        );

        let all_tracking = "https://example.com/post?utm_medium=social&gclid=123";
        assert_eq!(
            TextTransform::StripUrlTracking.apply(all_tracking).unwrap(),
            "https://example.com/post"
        );
        assert!(TextTransform::StripUrlTracking.apply("not a url").is_none());
    }

    #[test]
    fn formats_valid_json_only() {
        let raw = r#"{"b":2,"a":[1,3]}"#;
        let pretty = TextTransform::FormatJson.apply(raw).unwrap();
        assert!(pretty.contains('\n'));
        assert!(pretty.contains("  \"b\": 2"));
        assert!(TextTransform::FormatJson.apply("hello world").is_none());
    }

    #[test]
    fn qa_strip_url_tracking_must_not_eat_prose_after_url() {
        let res = TextTransform::StripUrlTracking.apply("https://example.com/post?utm_source=x check out this note");
        assert!(res.is_none(), "StripUrlTracking truncated non-URL prose to {res:?}");
    }
}
