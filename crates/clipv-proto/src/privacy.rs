use crate::types::AppSettings;

pub fn should_ignore_clip(
    settings: &AppSettings,
    mime: &str,
    text: Option<&str>,
    source_app: &str,
    sensitive_hint: bool,
    image_bytes: Option<usize>,
) -> bool {
    if settings.paused || sensitive_hint {
        return true;
    }

    let lower_mime = mime.to_ascii_lowercase();
    if lower_mime.contains("password") || lower_mime.contains("secret") {
        return true;
    }

    let lower_app = source_app.trim().to_ascii_lowercase();
    if !lower_app.is_empty()
        && settings.ignored_apps.iter().any(|pattern| {
            let p = pattern.trim().to_ascii_lowercase();
            !p.is_empty() && lower_app.contains(&p)
        })
    {
        return true;
    }

    if let Some(bytes) = image_bytes {
        let max_bytes = settings.max_image_mb.saturating_mul(1024 * 1024);
        if bytes == 0 || bytes > max_bytes {
            return true;
        }
    } else if let Some(t) = text {
        let trimmed = t.trim();
        if trimmed.is_empty() || trimmed.to_ascii_lowercase().starts_with("clipv-sync-v1:") {
            return true;
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::should_ignore_clip;
    use crate::types::AppSettings;

    #[test]
    fn blocks_password_managers_and_sensitive_hints() {
        let s = AppSettings::default();
        assert!(should_ignore_clip(&s, "text/plain", Some("s3cr3t"), "Bitwarden.desktop", false, None));
        assert!(should_ignore_clip(&s, "text/plain", Some("s3cr3t"), "org.keepassxc.KeePassXC", false, None));
        assert!(should_ignore_clip(&s, "text/plain", Some("s3cr3t"), "firefox.desktop", true, None));
        assert!(should_ignore_clip(&s, "x-kde-passwordManagerHint", Some("1"), "firefox.desktop", false, None));
        assert!(should_ignore_clip(&s, "text/plain", Some("   \n  "), "firefox.desktop", false, None));
        assert!(should_ignore_clip(
            &s,
            "text/plain",
            Some("clipv-sync-v1:100.64.0.1:47891:abcd"),
            "clipv-ui",
            false,
            None,
        ));
        assert!(!should_ignore_clip(&s, "text/plain", Some("hello"), "firefox.desktop", false, None));
    }

    #[test]
    fn qa_max_image_mb_zero_must_not_allow_unbounded_images() {
        let mut s = AppSettings::default();
        s.max_image_mb = 0;
        assert!(
            should_ignore_clip(&s, "image/png", None, "shot", false, Some(500 * 1024 * 1024)),
            "max_image_mb=0 bypassed image size cap"
        );
    }
}
