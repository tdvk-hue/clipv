use crate::keyring::{self, KeyState};
use crate::store::{self, Key, Loaded, VAULT_VERSION, VaultSnapshot};
use clipv_proto::classify::{classify_text, image_dimensions, sanitize_display};
use clipv_proto::ipc::{Reply, Request, runtime_dir};
use clipv_proto::privacy::should_ignore_clip;
use clipv_proto::search::fuzzy_token_score;
use clipv_proto::{
    AppSettings, ClipItem, ClipKind, FilterKind, RetentionMode, StatusInfo, sha256_hex,
};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use unicode_normalization::UnicodeNormalization;

pub fn data_dir() -> PathBuf {
    if let Ok(p) = std::env::var("CLIPV_DATA_DIR") {
        return PathBuf::from(p);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join(".local/share/clipv")
}

pub fn config_dir() -> PathBuf {
    if let Ok(p) = std::env::var("CLIPV_CONFIG_DIR") {
        return PathBuf::from(p);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join(".config/clipv")
}

const SAFETY_CAP_UNPINNED: usize = 5000;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn normalize_fold(s: &str) -> String {
    s.nfkc().flat_map(|c| c.to_lowercase()).collect()
}

pub struct State {
    data_dir: PathBuf,
    config_dir: PathBuf,
    runtime_dir: PathBuf,
    key: Option<Key>,
    vault_loaded: bool,
    keyring_status: String,
    next_id: u64,
    revision: u64,
    items: Vec<ClipItem>,
    settings: AppSettings,
}

impl State {
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn load() -> Self {
        let data_dir = data_dir();
        let config_dir = config_dir();
        let runtime_dir = runtime_dir();

        let _ = fs::create_dir_all(&data_dir);
        let _ = fs::create_dir_all(data_dir.join("blobs"));
        let _ = fs::create_dir_all(&config_dir);
        let _ = fs::create_dir_all(runtime_dir.join("outgoing"));
        let _ = fs::create_dir_all(runtime_dir.join("incoming"));

        let settings = load_settings(&config_dir);
        let (key, keyring_status) = match keyring::get_or_create() {
            KeyState::Ready(k) => (Some(k), "ready (unlocked)".to_string()),
            KeyState::Locked => (None, "locked (RAM-only until unlocked)".to_string()),
            KeyState::Unavailable(msg) => (None, format!("unavailable: {msg}")),
        };

        let mut next_id = 1;
        let mut items = Vec::new();
        let mut vault_loaded = false;
        if let Some(k) = &key {
            match store::load_vault(&data_dir.join("vault.enc"), k) {
                Loaded::Ok(snap) => {
                    next_id = snap.next_id.max(1);
                    items = snap.items;
                    vault_loaded = true;
                }
                Loaded::Missing => {
                    vault_loaded = true;
                }
                Loaded::Unreadable => {
                    vault_loaded = false;
                }
            }
        }

        let mut st = Self {
            data_dir,
            config_dir,
            runtime_dir,
            key,
            vault_loaded,
            keyring_status,
            next_id,
            revision: 1,
            items,
            settings,
        };
        if st.key.is_some() && st.vault_loaded {
            if st.enforce_retention() {
                st.persist();
            }
            st.gc_blobs();
        }
        st
    }

    #[cfg(test)]
    pub fn new_for_test(
        data_dir: PathBuf,
        config_dir: PathBuf,
        runtime_dir: PathBuf,
        key: Key,
    ) -> Self {
        let _ = fs::create_dir_all(data_dir.join("blobs"));
        let _ = fs::create_dir_all(&config_dir);
        let _ = fs::create_dir_all(runtime_dir.join("outgoing"));
        let _ = fs::create_dir_all(runtime_dir.join("incoming"));
        Self {
            data_dir,
            config_dir,
            runtime_dir,
            key: Some(key),
            vault_loaded: true,
            keyring_status: "ready (test)".into(),
            next_id: 1,
            revision: 1,
            items: Vec::new(),
            settings: AppSettings::default(),
        }
    }

    #[cfg(test)]
    pub fn new_locked_for_test(
        data_dir: PathBuf,
        config_dir: PathBuf,
        runtime_dir: PathBuf,
    ) -> Self {
        let _ = fs::create_dir_all(data_dir.join("blobs"));
        let _ = fs::create_dir_all(&config_dir);
        let _ = fs::create_dir_all(runtime_dir.join("outgoing"));
        let _ = fs::create_dir_all(runtime_dir.join("incoming"));
        Self {
            data_dir,
            config_dir,
            runtime_dir,
            key: None,
            vault_loaded: false,
            keyring_status: "locked (test)".into(),
            next_id: 1,
            revision: 1,
            items: Vec::new(),
            settings: AppSettings::default(),
        }
    }

    fn persist(&self) {
        if !self.vault_loaded {
            return;
        }
        let Some(k) = &self.key else { return };
        let snap = VaultSnapshot {
            version: VAULT_VERSION,
            next_id: self.next_id,
            items: self.items.clone(),
        };
        let _ = store::save_vault(&self.data_dir.join("vault.enc"), k, &snap);
    }

    pub(crate) fn unlock_with_key(&mut self, k: Key) {
        for it in &self.items {
            if let ClipKind::Image { blob_id, .. } = &it.kind {
                let fallback = self.runtime_dir.join("outgoing").join(format!("{blob_id}.img"));
                let blob_path = self.data_dir.join("blobs").join(format!("{blob_id}.enc"));
                if let Ok(bytes) = fs::read(&fallback) {
                    if store::save_blob(&blob_path, &k, &bytes).is_ok() {
                        let _ = fs::remove_file(&fallback);
                    }
                }
            }
        }

        match store::load_vault(&self.data_dir.join("vault.enc"), &k) {
            Loaded::Ok(snap) => {
                let mut merged = snap.items;
                let mut next_id = snap.next_id.max(1);
                for mut ram in std::mem::take(&mut self.items).into_iter().rev() {
                    if let Some(existing) = merged.iter_mut().find(|it| it.hash == ram.hash) {
                        existing.used_at = existing.used_at.max(ram.used_at);
                    } else {
                        ram.id = next_id;
                        next_id += 1;
                        merged.insert(0, ram);
                    }
                }
                self.items = merged;
                self.next_id = next_id;
                self.vault_loaded = true;
            }
            Loaded::Missing => {
                self.vault_loaded = true;
            }
            Loaded::Unreadable => {
                self.vault_loaded = false;
            }
        }

        self.key = Some(k);
        self.keyring_status = "ready (unlocked)".into();
        if self.vault_loaded {
            self.enforce_retention();
            self.gc_blobs();
            self.persist();
        }
    }

    fn try_refresh_key(&mut self) {
        if self.key.is_some() {
            return;
        }
        if let KeyState::Ready(k) = keyring::get_or_create() {
            self.unlock_with_key(k);
        }
    }

    fn gc_blobs(&self) {
        if self.key.is_none() || !self.vault_loaded {
            return;
        }
        let live: HashSet<&str> = self
            .items
            .iter()
            .filter_map(|it| match &it.kind {
                ClipKind::Image { blob_id, .. } => Some(blob_id.as_str()),
                _ => None,
            })
            .collect();
        if let Ok(entries) = fs::read_dir(self.data_dir.join("blobs")) {
            for ent in entries.flatten() {
                let name = ent.file_name();
                let name = name.to_string_lossy();
                if let Some(stem) = name.strip_suffix(".enc") {
                    if !live.contains(stem) {
                        let _ = fs::remove_file(ent.path());
                    }
                }
            }
        }
        if let Ok(entries) = fs::read_dir(self.runtime_dir.join("outgoing")) {
            for ent in entries.flatten() {
                let name = ent.file_name();
                let name = name.to_string_lossy();
                if let Some(stem) = [".png", ".jpg", ".webp", ".gif", ".bmp", ".img"]
                    .iter()
                    .find_map(|ext| name.strip_suffix(ext))
                {
                    if !live.contains(stem) {
                        let _ = fs::remove_file(ent.path());
                    }
                }
            }
        }
    }

    pub fn prune_expired(&mut self) -> bool {
        if self.settings.retention_mode != RetentionMode::Age {
            return false;
        }
        if self.enforce_retention() {
            self.revision += 1;
            self.persist();
            true
        } else {
            false
        }
    }

    fn enforce_retention(&mut self) -> bool {
        let before = self.items.len();
        let max_unpinned = match self.settings.retention_mode {
            RetentionMode::Age => {
                let days = self.settings.max_age_days.clamp(1, 3650) as u64;
                let cutoff = now_secs().saturating_sub(days * 86_400);
                self.items.retain(|it| it.pinned || it.used_at >= cutoff);
                SAFETY_CAP_UNPINNED
            }
            RetentionMode::Count => self.settings.max_items.max(10),
        };

        let mut unpinned_indices: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, it)| !it.pinned)
            .map(|(i, _)| i)
            .collect();

        if unpinned_indices.len() > max_unpinned {
            // Sort unpinned indices oldest used_at first so newest stay.
            unpinned_indices.sort_by_key(|&i| (self.items[i].used_at, self.items[i].id));
            let drop_count = unpinned_indices.len() - max_unpinned;
            let to_drop: HashSet<usize> = unpinned_indices.into_iter().take(drop_count).collect();
            let mut idx = 0;
            self.items.retain(|_| {
                let keep = !to_drop.contains(&idx);
                idx += 1;
                keep
            });
        }

        let changed = self.items.len() != before;
        if changed {
            self.gc_blobs();
        }
        changed
    }

    fn push_clip(
        &mut self,
        mime: String,
        text: Option<String>,
        html: Option<String>,
        image_path: Option<String>,
        source_app: String,
        sensitive: bool,
    ) -> Reply {
        self.try_refresh_key();

        if let Some(img_path) = image_path {
            let bytes = match fs::read(&img_path) {
                Ok(b) => b,
                Err(e) => return Reply::Error { message: format!("read image: {e}") },
            };
            // Remove incoming temp file once read (never delete unrelated paths)
            if std::path::Path::new(&img_path).starts_with(self.runtime_dir.join("incoming")) {
                let _ = fs::remove_file(&img_path);
            }

            if should_ignore_clip(&self.settings, &mime, None, &source_app, sensitive, Some(bytes.len())) {
                return Reply::Pushed { id: None, ignored: true };
            }

            let hash = sha256_hex(&bytes);
            let now = now_secs();
            if let Some(existing) = self.items.iter_mut().find(|it| it.hash == hash) {
                existing.used_at = now;
                if !source_app.is_empty() {
                    existing.source_app = sanitize_display(&source_app);
                }
                let id = existing.id;
                self.revision += 1;
                self.persist();
                return Reply::Pushed { id: Some(id), ignored: false };
            }

            let (width, height) = image_dimensions(&mime, &bytes);
            if let Some(k) = &self.key {
                let blob_path = self.data_dir.join("blobs").join(format!("{hash}.enc"));
                if let Err(e) = store::save_blob(&blob_path, k, &bytes) {
                    return Reply::Error { message: format!("save blob: {e}") };
                }
            } else {
                // RAM-only fallback when keyring is locked
                let fallback_path = self.runtime_dir.join("outgoing").join(format!("{hash}.img"));
                let _ = store::write_private(&fallback_path, &bytes);
            }

            let id = self.next_id;
            self.next_id += 1;
            let item = ClipItem {
                id,
                hash: hash.clone(),
                kind: ClipKind::Image {
                    mime: mime.clone(),
                    width,
                    height,
                    bytes: bytes.len(),
                    blob_id: hash,
                },
                text: format!("Image {width}×{height}"),
                preview: if width > 0 && height > 0 {
                    format!("Image · {width}×{height}")
                } else {
                    "Copied image".into()
                },
                html: None,
                mime,
                source_app: sanitize_display(&source_app),
                created_at: now,
                used_at: now,
                pinned: false,
                tag: None,
            };
            self.items.insert(0, item);
            self.enforce_retention();
            self.revision += 1;
            self.persist();
            return Reply::Pushed { id: Some(id), ignored: false };
        }

        let Some(raw_text) = text else {
            return Reply::Pushed { id: None, ignored: true };
        };

        if should_ignore_clip(&self.settings, &mime, Some(&raw_text), &source_app, sensitive, None) {
            return Reply::Pushed { id: None, ignored: true };
        }

        let hash = sha256_hex(raw_text.as_bytes());
        let now = now_secs();
        if let Some(existing) = self.items.iter_mut().find(|it| it.hash == hash) {
            existing.used_at = now;
            if !source_app.is_empty() {
                existing.source_app = sanitize_display(&source_app);
            }
            if html.is_some() {
                existing.html = html;
            }
            let id = existing.id;
            self.revision += 1;
            self.persist();
            return Reply::Pushed { id: Some(id), ignored: false };
        }

        let (kind, preview) = classify_text(&mime, &raw_text);
        let id = self.next_id;
        self.next_id += 1;
        let item = ClipItem {
            id,
            hash,
            kind,
            text: raw_text,
            preview,
            html,
            mime,
            source_app: sanitize_display(&source_app),
            created_at: now,
            used_at: now,
            pinned: false,
            tag: None,
        };
        self.items.insert(0, item);
        self.enforce_retention();
        self.revision += 1;
        self.persist();
        Reply::Pushed { id: Some(id), ignored: false }
    }

    fn materialize_image(&self, item: &ClipItem) -> Option<String> {
        let ClipKind::Image { blob_id, mime, .. } = &item.kind else {
            return None;
        };
        let ext = match mime.as_str() {
            "image/jpeg" => "jpg",
            "image/webp" => "webp",
            "image/gif" => "gif",
            "image/bmp" => "bmp",
            _ => "png",
        };
        let out_path = self.runtime_dir.join("outgoing").join(format!("{blob_id}.{ext}"));
        if out_path.exists() {
            return Some(out_path.to_string_lossy().into_owned());
        }
        if let Some(k) = &self.key {
            let enc_path = self.data_dir.join("blobs").join(format!("{blob_id}.enc"));
            if let Some(bytes) = store::load_blob(&enc_path, k) {
                if store::write_private(&out_path, &bytes).is_ok() {
                    return Some(out_path.to_string_lossy().into_owned());
                }
            }
        }
        let fallback = self.runtime_dir.join("outgoing").join(format!("{blob_id}.img"));
        if fallback.exists() {
            return Some(fallback.to_string_lossy().into_owned());
        }
        None
    }

    fn matches_filter(item: &ClipItem, filter: FilterKind) -> bool {
        match filter {
            FilterKind::All => true,
            FilterKind::Pinned => item.pinned,
            FilterKind::Text => matches!(item.kind, ClipKind::Text { .. } | ClipKind::Character { .. }),
            FilterKind::Images => matches!(item.kind, ClipKind::Image { .. }),
            FilterKind::Links => matches!(item.kind, ClipKind::Link { .. }),
            FilterKind::Code => matches!(item.kind, ClipKind::Code { .. }),
            FilterKind::Files => matches!(item.kind, ClipKind::File { .. }),
            FilterKind::Colors => matches!(item.kind, ClipKind::Color { .. }),
            FilterKind::Tag(t) => item.tag == Some(t),
        }
    }

    fn score_item(item: &ClipItem, tokens: &[String]) -> Option<i32> {
        if tokens.is_empty() {
            return Some(if item.pinned { 100 } else { 0 });
        }
        let hay_text = normalize_fold(&item.text);
        let hay_prev = normalize_fold(&item.preview);
        let hay_app = normalize_fold(&item.source_app);
        let hay_tag = item.tag.map(|t| t.label().to_ascii_lowercase()).unwrap_or_default();
        let hay_kind = match &item.kind {
            ClipKind::Code { language, .. } => format!("code {}", language.to_ascii_lowercase()),
            ClipKind::Link { domain, .. } => format!("link {}", domain.to_ascii_lowercase()),
            ClipKind::Color { hex, rgb, hsl, .. } => format!("color {} {} {}", hex.to_ascii_lowercase(), rgb, hsl),
            ClipKind::Image { .. } => "image picture screenshot".into(),
            ClipKind::File { paths, .. } => format!("file {}", paths.join(" ").to_ascii_lowercase()),
            ClipKind::Character { codepoint } => format!("emoji char {}", codepoint.to_ascii_lowercase()),
            ClipKind::Text { .. } => "text".into(),
        };

        let mut score = if item.pinned { 25 } else { 0 };
        for tok in tokens {
            let best = [
                fuzzy_token_score(&hay_prev, tok).map(|s| s + 20),
                fuzzy_token_score(&hay_text, tok),
                fuzzy_token_score(&hay_kind, tok).map(|s| s.min(36)),
                fuzzy_token_score(&hay_app, tok).map(|s| s.min(34)),
                fuzzy_token_score(&hay_tag, tok).map(|s| s.min(34)),
            ]
            .into_iter()
            .flatten()
            .max();
            if let Some(s) = best {
                score += s;
            } else {
                return None;
            }
        }
        Some(score)
    }

    pub fn handle(&mut self, req: Request) -> Reply {
        match req {
            Request::Ping => Reply::Pong,
            Request::Subscribe => Reply::Changed { version: self.revision },
            Request::Status => {
                self.prune_expired();
                let pinned_count = self.items.iter().filter(|i| i.pinned).count();
                let blob_count = self
                    .items
                    .iter()
                    .filter(|i| matches!(i.kind, ClipKind::Image { .. }))
                    .count();
                Reply::Status(StatusInfo {
                    version: env!("CARGO_PKG_VERSION").into(),
                    item_count: self.items.len(),
                    pinned_count,
                    blob_count,
                    keyring_status: self.keyring_status.clone(),
                    encrypted: self.key.is_some(),
                    paused: self.settings.paused,
                })
            }
            Request::GetSettings => Reply::Settings(self.settings.clone()),
            Request::UpdateSettings { settings } => {
                self.settings = settings;
                save_settings(&self.config_dir, &self.settings);
                if self.enforce_retention() {
                    self.revision += 1;
                }
                self.persist();
                Reply::Settings(self.settings.clone())
            }
            Request::PushClip { mime, text, html, image_path, source_app, sensitive } => {
                self.push_clip(mime, text, html, image_path, source_app, sensitive)
            }
            Request::List { query, filter, limit } => {
                self.prune_expired();
                let norm = normalize_fold(query.trim());
                let tokens: Vec<String> = norm.split_whitespace().map(str::to_string).collect();
                let mut scored: Vec<(i32, u64, u64, &ClipItem)> = self
                    .items
                    .iter()
                    .filter(|it| Self::matches_filter(it, filter))
                    .filter_map(|it| {
                        let s = Self::score_item(it, &tokens)?;
                        Some((s, it.used_at, it.id, it))
                    })
                    .collect();

                if tokens.is_empty() {
                    scored.sort_by(|a, b| b.3.pinned.cmp(&a.3.pinned).then(b.1.cmp(&a.1)).then(b.2.cmp(&a.2)));
                } else {
                    scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(b.2.cmp(&a.2)));
                }

                let limit = limit.clamp(1, 1000);
                let items: Vec<ClipItem> = scored.into_iter().take(limit).map(|x| x.3.clone()).collect();
                let pinned_total = self.items.iter().filter(|i| i.pinned).count();
                Reply::Items {
                    items,
                    total: self.items.len(),
                    pinned_total,
                }
            }
            Request::GetItem { id } => {
                let Some(item) = self.items.iter().find(|i| i.id == id).cloned() else {
                    return Reply::Error { message: "item not found".into() };
                };
                let image_file = self.materialize_image(&item);
                Reply::Item { item, image_file }
            }
            Request::Touch { id } => {
                if let Some(it) = self.items.iter_mut().find(|i| i.id == id) {
                    it.used_at = now_secs();
                    self.persist();
                    Reply::Ack
                } else {
                    Reply::Error { message: "item not found".into() }
                }
            }
            Request::TogglePin { id } => {
                if let Some(it) = self.items.iter_mut().find(|i| i.id == id) {
                    it.pinned = !it.pinned;
                    self.revision += 1;
                    self.persist();
                    Reply::Ack
                } else {
                    Reply::Error { message: "item not found".into() }
                }
            }
            Request::SetTag { id, tag } => {
                if let Some(it) = self.items.iter_mut().find(|i| i.id == id) {
                    it.tag = tag;
                    self.revision += 1;
                    self.persist();
                    Reply::Ack
                } else {
                    Reply::Error { message: "item not found".into() }
                }
            }
            Request::UpdateText { id, text } => {
                if text.trim().is_empty() {
                    return Reply::Error { message: "empty text".into() };
                }
                if !self.items.iter().any(|i| i.id == id) {
                    return Reply::Error { message: "item not found".into() };
                }
                if self.items.iter().any(|i| i.id == id && matches!(i.kind, ClipKind::Image { .. })) {
                    return Reply::Error { message: "cannot edit image text".into() };
                }
                let new_hash = sha256_hex(text.as_bytes());
                let dup_pinned = self
                    .items
                    .iter()
                    .any(|i| i.id != id && i.hash == new_hash && i.pinned);
                self.items.retain(|i| i.id == id || i.hash != new_hash);
                if let Some(it) = self.items.iter_mut().find(|i| i.id == id) {
                    let (kind, preview) = classify_text(&it.mime, &text);
                    it.hash = new_hash;
                    it.kind = kind;
                    it.preview = preview;
                    it.text = text;
                    it.html = None;
                    it.pinned |= dup_pinned;
                    it.used_at = now_secs();
                }
                self.gc_blobs();
                self.revision += 1;
                self.persist();
                Reply::Ack
            }
            Request::Delete { id } => {
                let before = self.items.len();
                self.items.retain(|i| i.id != id);
                if self.items.len() != before {
                    self.gc_blobs();
                    self.revision += 1;
                    self.persist();
                }
                Reply::Ack
            }
            Request::ClearUnpinned => {
                let before = self.items.len();
                self.items.retain(|i| i.pinned);
                if self.items.len() != before {
                    self.gc_blobs();
                    self.revision += 1;
                    self.persist();
                }
                Reply::Ack
            }
            Request::WipeAll => {
                self.items.clear();
                self.gc_blobs();
                let _ = fs::remove_file(self.data_dir.join("vault.enc"));
                let _ = fs::remove_dir_all(self.runtime_dir.join("outgoing"));
                let _ = fs::create_dir_all(self.runtime_dir.join("outgoing"));
                self.revision += 1;
                Reply::Ack
            }
        }
    }
}

fn load_settings(config_dir: &PathBuf) -> AppSettings {
    let p = config_dir.join("settings.json");
    match fs::read(&p) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => AppSettings::default(),
    }
}

fn save_settings(config_dir: &PathBuf, settings: &AppSettings) {
    if let Ok(bytes) = serde_json::to_vec_pretty(settings) {
        let _ = store::write_private(&config_dir.join("settings.json"), &bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipv_proto::TagColor;

    #[test]
    fn dedup_pin_preservation_and_eviction() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let mut st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::random());

        let Reply::Pushed { id: Some(id1), .. } = st.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some("first clip".into()),
            html: None,
            image_path: None,
            source_app: "kitty".into(),
            sensitive: false,
        }) else { panic!() };

        st.handle(Request::TogglePin { id: id1 });
        st.handle(Request::SetTag { id: id1, tag: Some(TagColor::Teal) });

        // Re-pushing same text preserves pin and tag and doesn't duplicate
        let Reply::Pushed { id: Some(id_dup), .. } = st.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some("first clip".into()),
            html: None,
            image_path: None,
            source_app: "kitty".into(),
            sensitive: false,
        }) else { panic!() };
        assert_eq!(id1, id_dup);

        // Push 12 more items with retention_mode = Count & max_items = 10 -> pinned item must survive!
        let mut settings = AppSettings::default();
        settings.retention_mode = RetentionMode::Count;
        settings.max_items = 10;
        st.handle(Request::UpdateSettings { settings });

        for i in 0..12 {
            st.handle(Request::PushClip {
                mime: "text/plain".into(),
                text: Some(format!("item {i}")),
                html: None,
                image_path: None,
                source_app: "firefox".into(),
                sensitive: false,
            });
        }

        let Reply::Items { items, .. } = st.handle(Request::List {
            query: String::new(),
            filter: FilterKind::All,
            limit: 50,
        }) else { panic!() };

        assert_eq!(items.len(), 11); // 10 unpinned + 1 pinned
        let pinned = items.iter().find(|i| i.id == id1).unwrap();
        assert!(pinned.pinned);
        assert_eq!(pinned.tag, Some(TagColor::Teal));
    }

    #[test]
    fn search_and_clear_unpinned() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let mut st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::random());

        let Reply::Pushed { id: Some(pin_id), .. } = st.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some("#3B82F6".into()),
            html: None,
            image_path: None,
            source_app: "figma".into(),
            sensitive: false,
        }) else { panic!() };
        st.handle(Request::TogglePin { id: pin_id });

        st.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some("https://github.com/boerdereinar/copyous".into()),
            html: None,
            image_path: None,
            source_app: "chrome".into(),
            sensitive: false,
        });

        let Reply::Items { items, .. } = st.handle(Request::List {
            query: "copyous".into(),
            filter: FilterKind::Links,
            limit: 20,
        }) else { panic!() };
        assert_eq!(items.len(), 1);

        st.handle(Request::ClearUnpinned);
        let Reply::Items { items, .. } = st.handle(Request::List {
            query: String::new(),
            filter: FilterKind::All,
            limit: 20,
        }) else { panic!() };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, pin_id);

        // Edit pin_id from color to URL -> re-classifies cleanly and keeps pin
        st.handle(Request::UpdateText {
            id: pin_id,
            text: "https://example.com/clean".into(),
        });
        let Reply::Item { item, .. } = st.handle(Request::GetItem { id: pin_id }) else { panic!() };
        assert!(item.pinned);
        assert!(matches!(item.kind, ClipKind::Link { ref domain, .. } if domain == "example.com"));
    }

    #[test]
    fn locked_startup_preserves_blobs_and_merges_vault_on_unlock() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let key = Key::random();

        // Populate encrypted vault with pinned text + image blob
        let mut st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::from_bytes(key.bytes()).unwrap());
        let Reply::Pushed { id: Some(pin_id), .. } = st.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some("important pinned".into()),
            html: None,
            image_path: None,
            source_app: "notes".into(),
            sensitive: false,
        }) else { panic!() };
        st.handle(Request::TogglePin { id: pin_id });

        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 10, 0, 0, 0, 10];
        let img_in = r.path().join("incoming/test.png");
        fs::write(&img_in, &png).unwrap();
        let Reply::Pushed { id: Some(img_id), .. } = st.handle(Request::PushClip {
            mime: "image/png".into(),
            text: None,
            html: None,
            image_path: Some(img_in.to_string_lossy().into_owned()),
            source_app: "shot".into(),
            sensitive: false,
        }) else { panic!() };
        let img_hash = sha256_hex(&png);
        let enc_blob = d.path().join("blobs").join(format!("{img_hash}.enc"));
        assert!(enc_blob.exists());
        drop(st);

        // Locked startup must NOT delete existing encrypted blobs
        let mut locked = State::new_locked_for_test(d.path().into(), c.path().into(), r.path().into());
        locked.gc_blobs();
        assert!(enc_blob.exists());

        // Capture a clip while locked
        locked.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some("captured while locked".into()),
            html: None,
            image_path: None,
            source_app: "browser".into(),
            sensitive: false,
        });

        // Unlocking merges vault items and RAM items with distinct IDs
        locked.unlock_with_key(Key::from_bytes(key.bytes()).unwrap());
        let Reply::Items { items, .. } = locked.handle(Request::List {
            query: String::new(),
            filter: FilterKind::All,
            limit: 50,
        }) else { panic!() };
        assert_eq!(items.len(), 3);
        assert!(items.iter().any(|i| i.text == "important pinned" && i.pinned));
        assert!(items.iter().any(|i| i.id == img_id));
        assert!(items.iter().any(|i| i.text == "captured while locked"));
        let unique_ids: HashSet<u64> = items.iter().map(|i| i.id).collect();
        assert_eq!(unique_ids.len(), 3);
    }

    #[test]
    fn delete_cleans_outgoing_image_file() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let mut st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::random());

        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 4, 0, 0, 0, 4];
        let img_in = r.path().join("incoming/pic.png");
        fs::write(&img_in, &png).unwrap();
        let Reply::Pushed { id: Some(img_id), .. } = st.handle(Request::PushClip {
            mime: "image/png".into(),
            text: None,
            html: None,
            image_path: Some(img_in.to_string_lossy().into_owned()),
            source_app: "shot".into(),
            sensitive: false,
        }) else { panic!() };

        let Reply::Item { image_file: Some(out), .. } = st.handle(Request::GetItem { id: img_id }) else { panic!() };
        let out_path = PathBuf::from(out);
        let hash = sha256_hex(&png);
        let enc_blob = d.path().join("blobs").join(format!("{hash}.enc"));
        assert!(out_path.exists());
        assert!(enc_blob.exists());

        st.handle(Request::Delete { id: img_id });
        assert!(!out_path.exists());
        assert!(!enc_blob.exists());
    }

    #[test]
    fn fuzzy_and_typo_search_finds_clips() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let mut st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::random());

        st.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some("https://github.com/boerdereinar/copyous".into()),
            html: None,
            image_path: None,
            source_app: "chrome".into(),
            sensitive: false,
        });

        let Reply::Items { items, .. } = st.handle(Request::List {
            query: "copous".into(),
            filter: FilterKind::All,
            limit: 10,
        }) else { panic!() };
        assert_eq!(items.len(), 1);
    }

    #[test]
    fn age_retention_prunes_old_unpinned_preserves_pinned_and_switches_to_count() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let mut st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::random());

        // Verify defaults & legacy JSON backward compatibility
        let def = AppSettings::default();
        assert_eq!(def.retention_mode, RetentionMode::Age);
        assert_eq!(def.max_age_days, 30);
        let legacy: AppSettings = serde_json::from_str(r#"{"max_items": 250}"#).unwrap();
        assert_eq!(legacy.retention_mode, RetentionMode::Age);
        assert_eq!(legacy.max_age_days, 30);

        // Push 3 items: old unpinned (35d ago), old pinned (35d ago), recent unpinned (5d ago)
        let Reply::Pushed { id: Some(old_unpinned_id), .. } = st.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some("old unpinned".into()),
            html: None,
            image_path: None,
            source_app: "notes".into(),
            sensitive: false,
        }) else { panic!() };
        let Reply::Pushed { id: Some(old_pinned_id), .. } = st.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some("old pinned".into()),
            html: None,
            image_path: None,
            source_app: "notes".into(),
            sensitive: false,
        }) else { panic!() };
        st.handle(Request::TogglePin { id: old_pinned_id });
        let Reply::Pushed { id: Some(recent_id), .. } = st.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some("recent unpinned".into()),
            html: None,
            image_path: None,
            source_app: "notes".into(),
            sensitive: false,
        }) else { panic!() };

        let now = now_secs();
        for it in &mut st.items {
            if it.id == old_unpinned_id || it.id == old_pinned_id {
                it.used_at = now.saturating_sub(35 * 86_400);
            } else if it.id == recent_id {
                it.used_at = now.saturating_sub(5 * 86_400);
            }
        }

        // Listing in default 30-day Age mode prunes old unpinned while keeping old pinned + recent
        let Reply::Items { items, .. } = st.handle(Request::List {
            query: String::new(),
            filter: FilterKind::All,
            limit: 50,
        }) else { panic!() };
        assert_eq!(items.len(), 2);
        assert!(items.iter().any(|i| i.id == old_pinned_id));
        assert!(items.iter().any(|i| i.id == recent_id));

        // Age 90d keeps a 45-day-old clip, then changing to 7d prunes it immediately
        let Reply::Pushed { id: Some(mid_id), .. } = st.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some("45 days old".into()),
            html: None,
            image_path: None,
            source_app: "notes".into(),
            sensitive: false,
        }) else { panic!() };
        if let Some(it) = st.items.iter_mut().find(|i| i.id == mid_id) {
            it.used_at = now.saturating_sub(45 * 86_400);
        }
        let mut s90 = st.settings.clone();
        s90.max_age_days = 90;
        st.handle(Request::UpdateSettings { settings: s90 });
        assert!(st.items.iter().any(|i| i.id == mid_id));

        let mut s7 = st.settings.clone();
        s7.max_age_days = 7;
        st.handle(Request::UpdateSettings { settings: s7 });
        assert!(!st.items.iter().any(|i| i.id == mid_id));

        // Switching to Count disables age-based deletion
        let Reply::Pushed { id: Some(very_old_id), .. } = st.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some("very old".into()),
            html: None,
            image_path: None,
            source_app: "notes".into(),
            sensitive: false,
        }) else { panic!() };
        if let Some(it) = st.items.iter_mut().find(|i| i.id == very_old_id) {
            it.used_at = now.saturating_sub(120 * 86_400);
        }
        let mut s_count = st.settings.clone();
        s_count.retention_mode = RetentionMode::Count;
        s_count.max_items = 50;
        st.handle(Request::UpdateSettings { settings: s_count });
        let Reply::Items { items, .. } = st.handle(Request::List {
            query: String::new(),
            filter: FilterKind::All,
            limit: 50,
        }) else { panic!() };
        assert!(items.iter().any(|i| i.id == very_old_id));
    }
}
