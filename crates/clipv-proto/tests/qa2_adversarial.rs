//! Adversarial QA, round 2. Each test documents a defect and fails until it is fixed.
use clipv_proto::ClipKind;
use clipv_proto::classify::classify_text;
use clipv_proto::transform::TextTransform;

/// Browsers treat `\` like `/` in http(s) URLs, so this link opens
/// evil.example. The card must not present it as google.com.
#[test]
fn qa2_link_card_must_not_show_a_domain_the_browser_will_not_open() {
    let (kind, _) = classify_text("text/plain", "https://evil.example\\@google.com/login");
    let ClipKind::Link { domain, .. } = kind else { panic!("not a link: {kind:?}") };
    assert_ne!(domain, "google.com", "link that opens evil.example is labelled google.com");
}

/// `ref` selects the branch on GitHub URLs; "Clean URL" must not change
/// where a link points.
#[test]
fn qa2_clean_url_must_not_remove_a_parameter_that_changes_the_page() {
    let url = "https://api.github.com/repos/o/r/contents/README.md?ref=develop";
    assert_eq!(TextTransform::StripUrlTracking.apply(url).as_deref(), Some(url));
}

/// Exploration only: hostile text must never panic the classifier or transforms.
#[test]
fn qa2_fuzz_classifier_and_transforms_never_panic() {
    let atoms = [
        "", " ", "\n", "\0", "#", "#ff", "#ÿÿÿ", "rgb(", "rgb(1,2,3)", "hsl(-1e9,50%,50%)", "http://", "https://",
        "https://a.b", "file://", "file:///", "%", "%E2", "%E2%80%AE", "%zz", "\u{202E}", "\u{FEFF}", "é", "ß", "İ",
        "𝔘", "👨‍👩‍👧", "{", "}", "[", "]", "\"", "\\", "?", "&", "=", "utm_=", "@", ":", "/", "copy", "cut", "<", ">", "</",
        "fn ", "-> ", ";", "SELECT ", "FROM ", "\t", "\r", "a", "0",
    ];
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..40_000 {
        let n = (next() % 9) as usize;
        let s: String = (0..n).map(|_| atoms[(next() % atoms.len() as u64) as usize]).collect();
        for mime in ["text/plain", "text/uri-list", "x-special/gnome-copied-files", ""] {
            let _ = classify_text(mime, &s);
        }
        for t in [
            TextTransform::TrimWhitespace,
            TextTransform::SingleLine,
            TextTransform::Lowercase,
            TextTransform::Uppercase,
            TextTransform::TitleCase,
            TextTransform::StripUrlTracking,
            TextTransform::FormatJson,
        ] {
            let _ = t.apply(&s);
        }
        let _ = clipv_proto::search::fuzzy_token_score(&s, "ab");
        let _ = clipv_proto::search::fuzzy_token_score("some haystack text", &s);
    }
}
