use crate::keyring::{self, KeyState};
use crate::store::{self, Key, Loaded};
use crate::sync::{SyncBundle, SyncPinRecord};
use clipv_proto::classify::{classify_text, image_dimensions, sanitize_display};
use clipv_proto::ipc::{Reply, Request, runtime_dir};
use clipv_proto::privacy::should_ignore_clip;
use clipv_proto::search::fuzzy_token_score;
use clipv_proto::sync_code::{decode_base64url, encode_base64url};
use clipv_proto::{
    AppSettings, ClipItem, ClipKind, DEFAULT_SYNC_PORT, FilterKind, PasteMode, RetentionMode,
    StatusInfo, SyncRole, SyncTombstone, sha256_hex,
};
use std::collections::{HashMap, HashSet};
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
/// Text clips larger than this are not recorded (keeps the vault and UI fast).
const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;
const MAX_HTML_BYTES: usize = 512 * 1024;
/// `List` replies carry at most this much text per item; `GetItem` returns everything.
const LIST_TEXT_BYTES: usize = 4096;
/// Decrypted images in the RAM-backed runtime dir are capped so weeks of
/// screenshots cannot pile up in memory.
const OUTGOING_CACHE_BYTES: u64 = 64 * 1024 * 1024;
const OUTGOING_KEEP_NEWEST: usize = 4;
const DECRYPTED_EXTS: [&str; 5] = [".png", ".jpg", ".webp", ".gif", ".bmp"];
/// Pictures claiming more pixels than this are not recorded: a few bytes can
/// declare a picture that needs gigabytes of memory to draw.
const MAX_IMAGE_PIXELS: u64 = 64_000_000;
/// Search looks at this much of each clip's text.
const SEARCH_TEXT_BYTES: usize = 64 * 1024;
const SYNC_TOMBSTONE_MAX_AGE_MS: u64 = 90 * 86_400 * 1000;
const MAX_SYNC_IMAGE_BYTES: usize = 20 * 1024 * 1024;

/// The limits every settings value must stay within, whether it came from
/// the app or from the settings file.
fn sanitize_settings(mut settings: AppSettings) -> AppSettings {
    settings.max_age_days = settings.max_age_days.clamp(1, 3650);
    settings.max_items = settings.max_items.max(10);
    settings.max_image_mb = settings.max_image_mb.min(100);
    settings.panel_opacity = if settings.panel_opacity.is_finite() {
        settings.panel_opacity.clamp(0.3, 1.0)
    } else {
        AppSettings::default().panel_opacity
    };
    settings.sync_hub_addr = settings.sync_hub_addr.trim().to_string();
    settings.sync_port = if settings.sync_port == 0 {
        DEFAULT_SYNC_PORT
    } else {
        settings.sync_port.max(1025)
    };
    settings
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn bump_ms(prev: u64) -> u64 {
    now_ms().max(prev.saturating_add(1))
}

fn normalize_loaded_pins(items: &mut [ClipItem]) {
    for it in items {
        if it.pinned && it.pin_updated_at == 0 {
            it.pin_updated_at = it.used_at.saturating_mul(1000).max(1);
        }
    }
}

fn normalize_fold(s: &str) -> String {
    s.nfkc().flat_map(|c| c.to_lowercase()).collect()
}

fn is_strictly_inside(dir: &std::path::Path, candidate: &std::path::Path) -> bool {
    let Ok(canon_dir) = fs::canonicalize(dir) else {
        return false;
    };
    let Ok(canon_cand) = fs::canonicalize(candidate) else {
        return false;
    };
    canon_cand.starts_with(&canon_dir) && canon_cand != canon_dir && canon_cand.is_file()
}

/// Moves a vault (and any encrypted image blobs) that cannot be opened out of
/// the way (never deletes them) so history can be saved again cleanly without
/// `gc_blobs()` wiping images that belong to the old vault.
fn quarantine_vault(data_dir: &std::path::Path) -> bool {
    let ts = now_secs();
    let from = data_dir.join("vault.enc");
    let to = data_dir.join(format!("vault.unreadable-{ts}.enc"));
    if fs::rename(from, to).is_err() {
        return false;
    }
    let blobs = data_dir.join("blobs");
    let has_blobs = fs::read_dir(&blobs)
        .map(|mut rd| rd.next().is_some())
        .unwrap_or(false);
    if has_blobs {
        let blobs_to = data_dir.join(format!("blobs.unreadable-{ts}"));
        if fs::rename(&blobs, blobs_to).is_ok() {
            let _ = fs::create_dir_all(&blobs);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&blobs, fs::Permissions::from_mode(0o700));
            }
        }
    }
    true
}

fn truncate_at_char_boundary(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Lightweight copy for list replies: long text is cut and rich HTML is
/// reduced to an empty "has formatting" marker.
fn list_view(item: &ClipItem) -> ClipItem {
    ClipItem {
        id: item.id,
        hash: item.hash.clone(),
        kind: item.kind.clone(),
        text: truncate_at_char_boundary(&item.text, LIST_TEXT_BYTES).to_string(),
        preview: item.preview.clone(),
        html: item.html.as_ref().map(|_| String::new()),
        mime: item.mime.clone(),
        source_app: item.source_app.clone(),
        created_at: item.created_at,
        used_at: item.used_at,
        pinned: item.pinned,
        pin_updated_at: item.pin_updated_at,
        tag: item.tag,
    }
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
    sync_tombstones: Vec<SyncTombstone>,
    settings: AppSettings,
    last_key_attempt: Option<std::time::Instant>,
}

impl State {
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn settings(&self) -> AppSettings {
        self.settings.clone()
    }
    pub fn pinned_count(&self) -> usize {
        self.items.iter().filter(|i| i.pinned).count()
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
        // Leftover capture files from a previous run are never picked up again.
        if let Ok(entries) = fs::read_dir(runtime_dir.join("incoming")) {
            for ent in entries.flatten() {
                let _ = fs::remove_file(ent.path());
            }
        }

        let settings = load_settings(&config_dir);
        let (key, mut keyring_status) = match keyring::get_or_create() {
            KeyState::Ready(k) => (Some(k), "ready (unlocked)".to_string()),
            KeyState::Locked => (None, "locked (RAM-only until unlocked)".to_string()),
            KeyState::Unavailable(msg) => (None, format!("unavailable: {msg}")),
        };

        let mut next_id = 1;
        let mut items = Vec::new();
        let mut sync_tombstones = Vec::new();
        let mut vault_loaded = false;
        if let Some(k) = &key {
            match store::load_vault(&data_dir.join("vault.enc"), k) {
                Loaded::Ok(mut snap) => {
                    next_id = snap.next_id.max(1);
                    normalize_loaded_pins(&mut snap.items);
                    items = snap.items;
                    sync_tombstones = snap.sync_tombstones;
                    vault_loaded = true;
                }
                Loaded::Missing => {
                    vault_loaded = true;
                }
                Loaded::Unreadable => {
                    vault_loaded = quarantine_vault(&data_dir);
                    keyring_status = if vault_loaded {
                        "ready (old vault was unreadable and set aside; started fresh)".to_string()
                    } else {
                        "ready, but vault is unreadable (history is NOT being saved)".to_string()
                    };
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
            sync_tombstones,
            settings,
            last_key_attempt: None,
        };
        st.prune_old_tombstones();
        if st.key.is_some() && st.vault_loaded {
            let persisted = if st.enforce_retention() {
                st.persist()
            } else {
                true
            };
            if persisted {
                st.gc_blobs();
            }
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
            sync_tombstones: Vec::new(),
            settings: AppSettings::default(),
            last_key_attempt: None,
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
            sync_tombstones: Vec::new(),
            settings: AppSettings::default(),
            last_key_attempt: None,
        }
    }

    fn persist(&self) -> bool {
        if !self.vault_loaded {
            return true;
        }
        let Some(k) = &self.key else {
            return true;
        };
        if let Err(e) = store::save_items(
            &self.data_dir.join("vault.enc"),
            k,
            self.next_id,
            &self.items,
            &self.sync_tombstones,
        ) {
            eprintln!("clipvd: could not save history: {e}");
            return false;
        }
        true
    }

    fn tombstone_ts(&self, hash: &str) -> u64 {
        self.sync_tombstones
            .iter()
            .filter(|t| t.hash == hash)
            .map(|t| t.deleted_at_ms)
            .max()
            .unwrap_or(0)
    }

    fn record_tombstone(&mut self, hash: &str, ts: u64) {
        if let Some(existing) = self.sync_tombstones.iter_mut().find(|t| t.hash == hash) {
            existing.deleted_at_ms = existing.deleted_at_ms.max(ts);
        } else {
            self.sync_tombstones.push(SyncTombstone {
                hash: hash.to_string(),
                deleted_at_ms: ts,
            });
        }
    }

    fn prune_old_tombstones(&mut self) {
        let cutoff = now_ms().saturating_sub(SYNC_TOMBSTONE_MAX_AGE_MS);
        self.sync_tombstones.retain(|t| t.deleted_at_ms >= cutoff);
    }

    pub fn set_sync_config(&mut self, role: SyncRole, hub_addr: Option<String>, port: Option<u16>) -> AppSettings {
        self.settings.sync_role = role;
        if let Some(addr) = hub_addr {
            self.settings.sync_hub_addr = addr;
        }
        if let Some(p) = port {
            self.settings.sync_port = p;
        }
        self.settings = sanitize_settings(self.settings.clone());
        save_settings(&self.config_dir, &self.settings);
        self.revision += 1;
        self.settings.clone()
    }

    pub(crate) fn unlock_with_key(&mut self, k: Key) {
        match store::load_vault(&self.data_dir.join("vault.enc"), &k) {
            Loaded::Ok(mut snap) => {
                normalize_loaded_pins(&mut snap.items);
                let mut merged = snap.items;
                let mut next_id = snap.next_id.max(1);
                for mut ram in std::mem::take(&mut self.items).into_iter().rev() {
                    if let Some(existing) = merged.iter_mut().find(|it| it.hash == ram.hash) {
                        existing.used_at = existing.used_at.max(ram.used_at);
                        if ram.pinned && (!existing.pinned || ram.pin_updated_at > existing.pin_updated_at) {
                            existing.pinned = true;
                            existing.pin_updated_at = ram.pin_updated_at;
                        }
                    } else {
                        ram.id = next_id;
                        next_id += 1;
                        merged.insert(0, ram);
                    }
                }
                for tomb in snap.sync_tombstones {
                    self.record_tombstone(&tomb.hash, tomb.deleted_at_ms);
                }
                self.items = merged;
                self.next_id = next_id;
                self.vault_loaded = true;
            }
            Loaded::Missing => {
                self.vault_loaded = true;
            }
            Loaded::Unreadable => {
                self.vault_loaded = quarantine_vault(&self.data_dir);
            }
        }

        if self.vault_loaded {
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
        }

        self.key = Some(k);
        self.keyring_status = if self.vault_loaded {
            "ready (unlocked)".into()
        } else {
            "ready, but vault is unreadable (history is NOT being saved)".into()
        };
        if self.vault_loaded {
            self.enforce_retention();
            if self.persist() {
                self.gc_blobs();
            }
        }
        // Saved history was merged in and clips were renumbered: every open
        // window must reload instead of acting on the old numbers.
        self.revision += 1;
    }

    fn try_refresh_key(&mut self) {
        // Unit tests must never talk to the real desktop keyring.
        if self.key.is_some() || cfg!(test) {
            return;
        }
        // While the keyring stays locked, ask it at most every few seconds
        // instead of on every single copy.
        let now = std::time::Instant::now();
        if self.last_key_attempt.is_some_and(|t| now.duration_since(t) < std::time::Duration::from_secs(5)) {
            return;
        }
        self.last_key_attempt = Some(now);
        if let KeyState::Ready(k) = keyring::get_or_create() {
            self.unlock_with_key(k);
        }
    }

    fn gc_blobs(&self) {
        let mut live: HashSet<String> = HashSet::new();
        for it in &self.items {
            if let ClipKind::Image { blob_id, .. } = &it.kind {
                live.insert(blob_id.clone());
            } else if it.text.len() > store::EXTERNAL_TEXT_BYTES {
                live.insert(store::text_blob_id(&it.hash));
            }
        }
        // Encrypted files are only tidied when the saved history is loaded;
        // otherwise they may belong to clips we cannot see yet.
        let tidy_encrypted = self.key.is_some() && self.vault_loaded;
        let encrypted = if tidy_encrypted { fs::read_dir(self.data_dir.join("blobs")).ok() } else { None };
        if let Some(entries) = encrypted {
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
                if let Some(stem) = DECRYPTED_EXTS
                    .iter()
                    .chain([".img", ".tmp"].iter())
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
            if self.persist() {
                self.gc_blobs();
            }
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

        self.items.len() != before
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
            let incoming_dir = self.runtime_dir.join("incoming");
            let img_p = std::path::Path::new(&img_path);
            if !is_strictly_inside(&incoming_dir, img_p) {
                return Reply::Error { message: "image path outside incoming dir".into() };
            }
            let file_len = match fs::metadata(img_p) {
                Ok(m) => usize::try_from(m.len()).unwrap_or(usize::MAX),
                Err(e) => return Reply::Error { message: format!("stat image: {e}") },
            };
            if should_ignore_clip(&self.settings, &mime, None, &source_app, sensitive, Some(file_len)) {
                let _ = fs::remove_file(img_p);
                return Reply::Pushed { id: None, ignored: true };
            }
            let bytes = match fs::read(img_p) {
                Ok(b) => b,
                Err(e) => return Reply::Error { message: format!("read image: {e}") },
            };
            let _ = fs::remove_file(img_p);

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
            if u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS {
                return Reply::Pushed { id: None, ignored: true };
            }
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
                pin_updated_at: 0,
                tag: None,
            };
            self.items.insert(0, item);
            let evicted = self.enforce_retention();
            self.revision += 1;
            if self.persist() && evicted {
                self.gc_blobs();
            }
            return Reply::Pushed { id: Some(id), ignored: false };
        }

        let Some(raw_text) = text else {
            return Reply::Pushed { id: None, ignored: true };
        };

        if raw_text.len() > MAX_TEXT_BYTES
            || should_ignore_clip(&self.settings, &mime, Some(&raw_text), &source_app, sensitive, None)
        {
            return Reply::Pushed { id: None, ignored: true };
        }
        let html = html.filter(|h| !h.trim().is_empty() && h.len() <= MAX_HTML_BYTES);

        let hash = sha256_hex(raw_text.as_bytes());
        let now = now_secs();
        if let Some(existing) = self.items.iter_mut().find(|it| it.hash == hash) {
            existing.used_at = now;
            if !source_app.is_empty() {
                existing.source_app = sanitize_display(&source_app);
            }
            // The newest copy decides: a plain copy drops older formatting.
            existing.html = html;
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
            pin_updated_at: 0,
            tag: None,
        };
        self.items.insert(0, item);
        let evicted = self.enforce_retention();
        self.revision += 1;
        if self.persist() && evicted {
            self.gc_blobs();
        }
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
                    self.trim_outgoing_cache();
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

    /// Drops the oldest decrypted image copies once the cache exceeds its
    /// budget. Encrypted originals are untouched; copies are re-created on
    /// demand. RAM-only `.img` captures (keyring locked) are never evicted.
    fn trim_outgoing_cache(&self) {
        let Ok(entries) = fs::read_dir(self.runtime_dir.join("outgoing")) else { return };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
            .flatten()
            .filter(|ent| {
                let name = ent.file_name();
                let name = name.to_string_lossy();
                DECRYPTED_EXTS.iter().any(|ext| name.ends_with(ext))
            })
            .filter_map(|ent| {
                let meta = ent.metadata().ok()?;
                Some((meta.modified().ok()?, meta.len(), ent.path()))
            })
            .collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        if total <= OUTGOING_CACHE_BYTES {
            return;
        }
        files.sort_by_key(|f| f.0);
        let evictable = files.len().saturating_sub(OUTGOING_KEEP_NEWEST);
        for (_, len, path) in files.into_iter().take(evictable) {
            if total <= OUTGOING_CACHE_BYTES {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(len);
            }
        }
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

    fn score_item(item: &ClipItem, tokens: &[String], pin_to_top: bool) -> Option<i32> {
        if tokens.is_empty() {
            return Some(if pin_to_top && item.pinned { 100 } else { 0 });
        }
        let hay_text = normalize_fold(truncate_at_char_boundary(&item.text, SEARCH_TEXT_BYTES));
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

        let mut score = if pin_to_top && item.pinned { 25 } else { 0 };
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
                self.try_refresh_key();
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
                let settings = sanitize_settings(settings);
                if settings == self.settings {
                    return Reply::Settings(settings);
                }
                let order_changed = settings.pin_to_top != self.settings.pin_to_top;
                self.settings = settings;
                save_settings(&self.config_dir, &self.settings);
                // Only rewrite the vault when the new limits actually removed clips.
                if self.enforce_retention() {
                    self.revision += 1;
                    if self.persist() {
                        self.gc_blobs();
                    }
                } else if order_changed {
                    self.revision += 1;
                }
                Reply::Settings(self.settings.clone())
            }
            Request::PushClip { mime, text, html, image_path, source_app, sensitive } => {
                self.push_clip(mime, text, html, image_path, source_app, sensitive)
            }
            Request::List { query, filter, limit } => {
                // Once the keyring unlocks, saved history shows up when the
                // window is opened, not only after the next copy.
                self.try_refresh_key();
                self.prune_expired();
                let pin_to_top = self.settings.pin_to_top;
                let norm = normalize_fold(query.trim());
                let tokens: Vec<String> = norm.split_whitespace().map(str::to_string).collect();
                let mut scored: Vec<(i32, u64, u64, &ClipItem)> = self
                    .items
                    .iter()
                    .filter(|it| Self::matches_filter(it, filter))
                    .filter_map(|it| {
                        let s = Self::score_item(it, &tokens, pin_to_top)?;
                        Some((s, it.used_at, it.id, it))
                    })
                    .collect();

                if tokens.is_empty() {
                    if pin_to_top {
                        scored.sort_by(|a, b| b.3.pinned.cmp(&a.3.pinned).then(b.1.cmp(&a.1)).then(b.2.cmp(&a.2)));
                    } else {
                        scored.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)));
                    }
                } else {
                    scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(b.2.cmp(&a.2)));
                }

                let limit = limit.clamp(1, 1000);
                let items: Vec<ClipItem> = scored.into_iter().take(limit).map(|x| list_view(x.3)).collect();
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
                if let Some(idx) = self.items.iter().position(|i| i.id == id) {
                    let hash = self.items[idx].hash.clone();
                    let tomb = self.tombstone_ts(&hash);
                    let prev = self.items[idx].pin_updated_at.max(tomb);
                    let ts = bump_ms(prev);
                    let now_pinned = !self.items[idx].pinned;
                    self.items[idx].pinned = now_pinned;
                    self.items[idx].pin_updated_at = ts;
                    if !now_pinned {
                        self.record_tombstone(&hash, ts);
                        self.prune_old_tombstones();
                    }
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
                    if it.pinned {
                        it.pin_updated_at = bump_ms(it.pin_updated_at);
                    }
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
                if text.len() > MAX_TEXT_BYTES {
                    return Reply::Error { message: "text too large".into() };
                }
                let Some(idx) = self.items.iter().position(|i| i.id == id) else {
                    return Reply::Error { message: "item not found".into() };
                };
                if matches!(self.items[idx].kind, ClipKind::Image { .. }) {
                    return Reply::Error { message: "cannot edit image text".into() };
                }
                let old_hash = self.items[idx].hash.clone();
                let was_pinned = self.items[idx].pinned;
                let prev_pin_ts = self.items[idx].pin_updated_at;
                let new_hash = sha256_hex(text.as_bytes());
                let dup_pinned = self
                    .items
                    .iter()
                    .any(|i| i.id != id && i.hash == new_hash && i.pinned);
                let dup_pin_ts = self
                    .items
                    .iter()
                    .filter(|i| i.id != id && i.hash == new_hash)
                    .map(|i| i.pin_updated_at)
                    .max()
                    .unwrap_or(0);
                let dup_tag = self
                    .items
                    .iter()
                    .find(|i| i.id != id && i.hash == new_hash)
                    .and_then(|i| i.tag);
                let mut edit_ts = None;
                if was_pinned && new_hash != old_hash {
                    let ts = bump_ms(prev_pin_ts.max(self.tombstone_ts(&old_hash)));
                    self.record_tombstone(&old_hash, ts);
                    edit_ts = Some(ts);
                }
                self.items.retain(|i| i.id == id || i.hash != new_hash);
                let new_tomb = self.tombstone_ts(&new_hash);
                if let Some(it) = self.items.iter_mut().find(|i| i.id == id) {
                    let (kind, preview) = classify_text("text/plain", &text);
                    it.mime = if matches!(kind, ClipKind::File { .. }) {
                        if it.mime.eq_ignore_ascii_case("text/uri-list")
                            || it.mime.eq_ignore_ascii_case("x-special/gnome-copied-files")
                        {
                            it.mime.clone()
                        } else {
                            "text/uri-list".into()
                        }
                    } else {
                        "text/plain".into()
                    };
                    it.hash = new_hash;
                    it.kind = kind;
                    it.preview = preview;
                    it.text = text;
                    it.html = None;
                    it.pinned |= dup_pinned;
                    if it.pinned {
                        let base = edit_ts.unwrap_or(prev_pin_ts).max(dup_pin_ts).max(new_tomb);
                        it.pin_updated_at = bump_ms(base);
                    }
                    if it.tag.is_none() {
                        it.tag = dup_tag;
                    }
                    it.used_at = now_secs();
                }
                self.prune_old_tombstones();
                self.revision += 1;
                if self.persist() {
                    self.gc_blobs();
                }
                Reply::Ack
            }
            Request::Delete { id } => {
                let deleted_pin = self
                    .items
                    .iter()
                    .find(|i| i.id == id && i.pinned)
                    .map(|i| (i.hash.clone(), i.pin_updated_at));
                let before = self.items.len();
                self.items.retain(|i| i.id != id);
                if self.items.len() != before {
                    if let Some((hash, prev_ts)) = deleted_pin {
                        let ts = bump_ms(prev_ts.max(self.tombstone_ts(&hash)));
                        self.record_tombstone(&hash, ts);
                        self.prune_old_tombstones();
                    }
                    self.revision += 1;
                    if self.persist() {
                        self.gc_blobs();
                    }
                }
                Reply::Ack
            }
            Request::ClearUnpinned => {
                let before = self.items.len();
                self.items.retain(|i| i.pinned);
                if self.items.len() != before {
                    self.revision += 1;
                    if self.persist() {
                        self.gc_blobs();
                    }
                }
                Reply::Ack
            }
            Request::WipeAll => {
                let pinned_hashes: Vec<(String, u64)> = self
                    .items
                    .iter()
                    .filter(|i| i.pinned)
                    .map(|i| (i.hash.clone(), i.pin_updated_at))
                    .collect();
                for (hash, prev_ts) in pinned_hashes {
                    let ts = bump_ms(prev_ts.max(self.tombstone_ts(&hash)));
                    self.record_tombstone(&hash, ts);
                }
                self.prune_old_tombstones();
                self.items.clear();
                // "Wipe all" means all: also blobs we cannot index right now
                // (keyring locked) and any vault that was set aside earlier.
                let _ = fs::remove_dir_all(self.data_dir.join("blobs"));
                let _ = fs::create_dir_all(self.data_dir.join("blobs"));
                if let Ok(entries) = fs::read_dir(&self.data_dir) {
                    for ent in entries.flatten() {
                        let name = ent.file_name();
                        let name = name.to_string_lossy();
                        if name.starts_with("vault.unreadable-") {
                            let _ = fs::remove_file(ent.path());
                        } else if name.starts_with("blobs.unreadable-") {
                            let _ = fs::remove_dir_all(ent.path());
                        }
                    }
                }
                let _ = fs::remove_file(self.data_dir.join("vault.enc"));
                let _ = fs::remove_dir_all(self.runtime_dir.join("outgoing"));
                let _ = fs::create_dir_all(self.runtime_dir.join("outgoing"));
                if !self.sync_tombstones.is_empty() {
                    self.persist();
                }
                self.revision += 1;
                Reply::Ack
            }
            Request::GetSyncStatus
            | Request::GetPairingCode
            | Request::ApplyPairingCode { .. }
            | Request::SyncNow
            | Request::ResetSyncKey => Reply::Error {
                message: "sync requests must go through server".into(),
            },
        }
    }

    pub fn sync_digest_and_hashes(&self) -> (String, Vec<String>) {
        let mut pins: Vec<(&str, u64, &str)> = self
            .items
            .iter()
            .filter(|i| i.pinned)
            .map(|i| {
                let tag = i.tag.map(|t| t.label()).unwrap_or("");
                (i.hash.as_str(), i.pin_updated_at, tag)
            })
            .collect();
        pins.sort_by(|a, b| a.0.cmp(b.0));

        let mut tombs: Vec<(&str, u64)> = self
            .sync_tombstones
            .iter()
            .map(|t| (t.hash.as_str(), t.deleted_at_ms))
            .collect();
        tombs.sort_by(|a, b| a.0.cmp(b.0));

        let mut canonical = String::new();
        for (h, ts, tag) in &pins {
            canonical.push_str("P:");
            canonical.push_str(h);
            canonical.push(':');
            canonical.push_str(&ts.to_string());
            canonical.push(':');
            canonical.push_str(tag);
            canonical.push('\n');
        }
        for (h, ts) in &tombs {
            canonical.push_str("T:");
            canonical.push_str(h);
            canonical.push(':');
            canonical.push_str(&ts.to_string());
            canonical.push('\n');
        }
        let image_hashes: Vec<String> = self
            .items
            .iter()
            .filter(|i| i.pinned && matches!(i.kind, ClipKind::Image { .. }))
            .map(|i| i.hash.clone())
            .collect();
        (sha256_hex(canonical.as_bytes()), image_hashes)
    }

    fn load_image_bytes_for_sync(&self, blob_id: &str) -> Option<Vec<u8>> {
        if let Some(k) = &self.key {
            let p = self.data_dir.join("blobs").join(format!("{blob_id}.enc"));
            if let Some(plain) = store::load_blob(&p, k) {
                return Some(plain.to_vec());
            }
        }
        let fallback = self.runtime_dir.join("outgoing").join(format!("{blob_id}.img"));
        fs::read(&fallback).ok()
    }

    pub fn export_sync_bundle(&self, peer_have_image_hashes: &HashSet<String>) -> SyncBundle {
        let pins = self
            .items
            .iter()
            .filter(|i| i.pinned)
            .map(|it| {
                let (is_image, image_b64) = match &it.kind {
                    ClipKind::Image { blob_id, .. } => {
                        let b64 = if peer_have_image_hashes.contains(&it.hash) {
                            None
                        } else {
                            self.load_image_bytes_for_sync(blob_id)
                                .filter(|b| !b.is_empty() && b.len() <= MAX_SYNC_IMAGE_BYTES)
                                .map(|b| encode_base64url(&b))
                        };
                        (true, b64)
                    }
                    _ => (false, None),
                };
                SyncPinRecord {
                    hash: it.hash.clone(),
                    mime: it.mime.clone(),
                    text: if is_image { String::new() } else { it.text.clone() },
                    html: it.html.clone(),
                    source_app: it.source_app.clone(),
                    created_at: it.created_at,
                    used_at: it.used_at,
                    pin_updated_at: it.pin_updated_at,
                    tag: it.tag,
                    is_image,
                    image_b64,
                }
            })
            .collect();

        SyncBundle {
            pins,
            tombstones: self.sync_tombstones.clone(),
        }
    }

    pub fn merge_sync_bundle(&mut self, bundle: SyncBundle) -> bool {
        let mut items_changed = false;
        let mut tomb_changed = false;

        for tomb in bundle.tombstones {
            if tomb.hash.is_empty() {
                continue;
            }
            if tomb.deleted_at_ms > self.tombstone_ts(&tomb.hash) {
                self.record_tombstone(&tomb.hash, tomb.deleted_at_ms);
                tomb_changed = true;
            }
        }
        self.prune_old_tombstones();

        let tomb_map: HashMap<String, u64> = self
            .sync_tombstones
            .iter()
            .map(|t| (t.hash.clone(), t.deleted_at_ms))
            .collect();

        for it in &mut self.items {
            if it.pinned {
                if let Some(&del_ts) = tomb_map.get(&it.hash) {
                    if del_ts > it.pin_updated_at {
                        it.pinned = false;
                        it.pin_updated_at = del_ts;
                        items_changed = true;
                    }
                }
            }
        }

        for rec in bundle.pins {
            if rec.hash.is_empty() {
                continue;
            }
            let effective_ts = if rec.pin_updated_at == 0 {
                rec.used_at.saturating_mul(1000).max(1)
            } else {
                rec.pin_updated_at
            };
            if tomb_map.get(&rec.hash).copied().unwrap_or(0) >= effective_ts {
                continue;
            }

            if let Some(existing) = self.items.iter_mut().find(|i| i.hash == rec.hash) {
                if !existing.pinned {
                    let prev_ts = existing.pin_updated_at;
                    existing.pinned = true;
                    existing.pin_updated_at = effective_ts;
                    existing.used_at = existing.used_at.max(rec.used_at);
                    if existing.tag.is_none() || effective_ts > prev_ts {
                        existing.tag = rec.tag;
                    }
                    if existing.html.is_none() {
                        existing.html = rec.html.clone().filter(|h| !h.trim().is_empty() && h.len() <= MAX_HTML_BYTES);
                    }
                    items_changed = true;
                } else if effective_ts > existing.pin_updated_at {
                    existing.pin_updated_at = effective_ts;
                    existing.tag = rec.tag;
                    existing.used_at = existing.used_at.max(rec.used_at);
                    if let Some(h) = rec.html.clone().filter(|h| !h.trim().is_empty() && h.len() <= MAX_HTML_BYTES) {
                        existing.html = Some(h);
                    }
                    items_changed = true;
                }
                continue;
            }

            if rec.is_image {
                let Some(b64) = rec.image_b64 else {
                    continue;
                };
                let Ok(bytes) = decode_base64url(&b64) else {
                    continue;
                };
                if bytes.is_empty() || bytes.len() > MAX_SYNC_IMAGE_BYTES {
                    continue;
                }
                if sha256_hex(&bytes) != rec.hash {
                    continue;
                }
                let (width, height) = image_dimensions(&rec.mime, &bytes);
                if width > 0 && height > 0 && (width as u64).saturating_mul(height as u64) > MAX_IMAGE_PIXELS {
                    continue;
                }
                if let Some(k) = &self.key {
                    let blob_path = self.data_dir.join("blobs").join(format!("{}.enc", rec.hash));
                    if store::save_blob(&blob_path, k, &bytes).is_err() {
                        continue;
                    }
                } else {
                    let fallback = self.runtime_dir.join("outgoing").join(format!("{}.img", rec.hash));
                    let _ = store::write_private(&fallback, &bytes);
                }
                let id = self.next_id;
                self.next_id += 1;
                let item = ClipItem {
                    id,
                    hash: rec.hash.clone(),
                    kind: ClipKind::Image {
                        mime: rec.mime.clone(),
                        width,
                        height,
                        bytes: bytes.len(),
                        blob_id: rec.hash,
                    },
                    text: format!("Image {width}×{height}"),
                    preview: if width > 0 && height > 0 {
                        format!("Image · {width}×{height}")
                    } else {
                        "Copied image".into()
                    },
                    html: None,
                    mime: rec.mime,
                    source_app: sanitize_display(&rec.source_app),
                    created_at: rec.created_at,
                    used_at: rec.used_at,
                    pinned: true,
                    pin_updated_at: effective_ts,
                    tag: rec.tag,
                };
                self.items.push(item);
                items_changed = true;
            } else {
                if rec.text.len() > MAX_TEXT_BYTES || rec.text.trim().is_empty() {
                    continue;
                }
                if sha256_hex(rec.text.as_bytes()) != rec.hash {
                    continue;
                }
                let (kind, preview) = classify_text(&rec.mime, &rec.text);
                let html = rec.html.filter(|h| !h.trim().is_empty() && h.len() <= MAX_HTML_BYTES);
                let id = self.next_id;
                self.next_id += 1;
                let item = ClipItem {
                    id,
                    hash: rec.hash,
                    kind,
                    text: rec.text,
                    preview,
                    html,
                    mime: rec.mime,
                    source_app: sanitize_display(&rec.source_app),
                    created_at: rec.created_at,
                    used_at: rec.used_at,
                    pinned: true,
                    pin_updated_at: effective_ts,
                    tag: rec.tag,
                };
                self.items.push(item);
                items_changed = true;
            }
        }

        if items_changed {
            self.revision += 1;
            if self.persist() {
                self.gc_blobs();
            }
        } else if tomb_changed {
            self.persist();
        }

        items_changed
    }
}

fn load_settings(config_dir: &PathBuf) -> AppSettings {
    let p = config_dir.join("settings.json");
    let Ok(bytes) = fs::read(&p) else {
        return AppSettings::default();
    };
    let raw_obj = serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|v| match v {
            serde_json::Value::Object(m) => Some(m),
            _ => None,
        });

    let mut loaded = if let Ok(s) = serde_json::from_slice::<AppSettings>(&bytes) {
        sanitize_settings(s)
    } else {
        // One value is wrong. Keep every value that is fine instead of throwing
        // the whole file away (which would switch "pause" off again).
        let mut good = match serde_json::to_value(AppSettings::default()) {
            Ok(serde_json::Value::Object(m)) => m,
            _ => return AppSettings::default(),
        };
        if let Some(ref file) = raw_obj {
            for (k, v) in file {
                if !good.contains_key(k) {
                    continue;
                }
                let previous = good.insert(k.clone(), v.clone());
                if serde_json::from_value::<AppSettings>(serde_json::Value::Object(good.clone())).is_err() {
                    eprintln!("clipvd: ignoring invalid setting {k:?}");
                    if let Some(prev) = previous {
                        good.insert(k.clone(), prev);
                    }
                }
            }
        }
        sanitize_settings(serde_json::from_value(serde_json::Value::Object(good)).unwrap_or_default())
    };

    if let Some(ref file) = raw_obj {
        if !file.contains_key("paste_mode")
            && file.get("auto_paste").and_then(|v| v.as_bool()) == Some(false)
        {
            loaded.paste_mode = PasteMode::CopyOnly;
        }
    }
    loaded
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
    fn list_is_lightweight_but_get_item_returns_everything() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let mut st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::random());

        let long = "æøå ".repeat(5000);
        let Reply::Pushed { id: Some(id), .. } = st.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some(long.clone()),
            html: Some("<b>rich</b>".into()),
            image_path: None,
            source_app: "browser".into(),
            sensitive: false,
        }) else { panic!() };

        let Reply::Items { items, .. } = st.handle(Request::List {
            query: String::new(),
            filter: FilterKind::All,
            limit: 10,
        }) else { panic!() };
        assert!(items[0].text.len() <= LIST_TEXT_BYTES);
        assert!(long.starts_with(&items[0].text));
        assert_eq!(items[0].html.as_deref(), Some(""));

        let Reply::Item { item, .. } = st.handle(Request::GetItem { id }) else { panic!() };
        assert_eq!(item.text, long);
        assert_eq!(item.html.as_deref(), Some("<b>rich</b>"));

        // Oversized text is skipped instead of bloating the vault
        let Reply::Pushed { ignored, .. } = st.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some("x".repeat(MAX_TEXT_BYTES + 1)),
            html: None,
            image_path: None,
            source_app: "browser".into(),
            sensitive: false,
        }) else { panic!() };
        assert!(ignored);
    }

    #[test]
    fn unreadable_vault_is_set_aside_not_overwritten_or_lost() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        fs::write(d.path().join("vault.enc"), b"CLPVgarbage that will not decrypt").unwrap();
        fs::create_dir_all(d.path().join("blobs")).unwrap();
        fs::write(d.path().join("blobs/abc123.enc"), b"CLPBencrypted-image").unwrap();

        let mut st = State::new_locked_for_test(d.path().into(), c.path().into(), r.path().into());
        st.unlock_with_key(Key::random());
        st.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some("saved after recovery".into()),
            html: None,
            image_path: None,
            source_app: "notes".into(),
            sensitive: false,
        });

        let names: Vec<String> = fs::read_dir(d.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().any(|n| n.starts_with("vault.unreadable-")));
        let blobs_backup = names.iter().find(|n| n.starts_with("blobs.unreadable-")).unwrap();
        assert_eq!(
            fs::read(d.path().join(blobs_backup).join("abc123.enc")).unwrap(),
            b"CLPBencrypted-image"
        );
        // A fresh, readable vault is being written again
        assert!(names.iter().any(|n| n == "vault.enc"));
        let kept = fs::read(d.path().join(names.iter().find(|n| n.starts_with("vault.unreadable-")).unwrap())).unwrap();
        assert_eq!(kept, b"CLPVgarbage that will not decrypt");

        // WipeAll removes both the fresh vault and any quarantined backups
        st.handle(Request::WipeAll);
        let after_wipe: Vec<String> = fs::read_dir(d.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(!after_wipe.iter().any(|n| n.starts_with("vault.unreadable-")));
        assert!(!after_wipe.iter().any(|n| n.starts_with("blobs.unreadable-")));
    }

    #[test]
    fn decrypted_image_cache_is_bounded() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::random());

        let out = r.path().join("outgoing");
        let chunk = vec![0u8; 12 * 1024 * 1024];
        for i in 0..8 {
            fs::write(out.join(format!("img{i}.png")), &chunk).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        fs::write(out.join("locked-capture.img"), b"only copy").unwrap();
        st.trim_outgoing_cache();

        let total: u64 = fs::read_dir(&out).unwrap().flatten().map(|e| e.metadata().unwrap().len()).sum();
        assert!(total <= OUTGOING_CACHE_BYTES + 16);
        assert!(!out.join("img0.png").exists());
        assert!(out.join("img7.png").exists());
        assert!(out.join("locked-capture.img").exists());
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

    #[test]
    fn qa_push_clip_path_traversal_must_not_delete_outside_incoming() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let mut st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::random());

        let victim = r.path().join("victim.txt");
        fs::write(&victim, b"user data").unwrap();

        let _ = st.handle(Request::PushClip {
            mime: "image/png".into(),
            text: None,
            html: None,
            image_path: Some(r.path().join("incoming/../victim.txt").to_string_lossy().into_owned()),
            source_app: "evil".into(),
            sensitive: true,
        });
        assert!(victim.exists(), "PushClip deleted file outside incoming/ via '..' traversal");
    }

    #[test]
    fn qa_unlock_with_unreadable_vault_must_preserve_locked_image() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        fs::write(d.path().join("vault.enc"), b"CLPVcorrupt").unwrap();

        let mut locked = State::new_locked_for_test(d.path().into(), c.path().into(), r.path().into());
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 4, 0, 0, 0, 4];
        let img_in = r.path().join("incoming/locked.png");
        fs::write(&img_in, &png).unwrap();
        let Reply::Pushed { id: Some(img_id), .. } = locked.handle(Request::PushClip {
            mime: "image/png".into(),
            text: None,
            html: None,
            image_path: Some(img_in.to_string_lossy().into_owned()),
            source_app: "shot".into(),
            sensitive: false,
        }) else { panic!() };

        locked.unlock_with_key(Key::random());
        let Reply::Item { image_file, .. } = locked.handle(Request::GetItem { id: img_id }) else { panic!() };
        assert!(
            image_file.as_deref().is_some_and(|p| std::path::Path::new(p).exists()),
            "image captured while locked was lost when unreadable vault was quarantined"
        );
    }

    #[test]
    fn qa_update_text_must_enforce_size_limit_and_reset_file_mime() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let mut st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::random());

        let Reply::Pushed { id: Some(id), .. } = st.handle(Request::PushClip {
            mime: "text/uri-list".into(),
            text: Some("file:///tmp/doc.txt".into()),
            html: None,
            image_path: None,
            source_app: "files".into(),
            sensitive: false,
        }) else { panic!() };

        let r = st.handle(Request::UpdateText {
            id,
            text: "x".repeat(MAX_TEXT_BYTES + 1),
        });
        assert!(matches!(r, Reply::Error { .. }), "UpdateText accepted > MAX_TEXT_BYTES payload: {r:?}");

        st.handle(Request::UpdateText {
            id,
            text: "plain edited text".into(),
        });
        let Reply::Item { item, .. } = st.handle(Request::GetItem { id }) else { panic!() };
        assert_eq!(item.mime, "text/plain", "editing file clip to plain text left stale MIME");
    }

    // ---- Adversarial QA, round 2: each test fails until the defect is fixed ----

    fn qa2_push_text(st: &mut State, text: &str, html: Option<&str>) -> u64 {
        let Reply::Pushed { id: Some(id), .. } = st.handle(Request::PushClip {
            mime: "text/plain".into(),
            text: Some(text.into()),
            html: html.map(str::to_string),
            image_path: None,
            source_app: "qa".into(),
            sensitive: false,
        }) else { panic!("push failed") };
        id
    }

    fn qa2_png_header(w: u32, h: u32) -> Vec<u8> {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
        png.extend_from_slice(&w.to_be_bytes());
        png.extend_from_slice(&h.to_be_bytes());
        png
    }

    /// Unlocking renumbers clips captured while locked. Without a change
    /// notice, an open window keeps the old numbers and acts on other clips.
    #[test]
    fn qa2_unlock_must_not_silently_repoint_ids_at_other_clips() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let key_bytes = [7u8; 32];
        {
            let mut saved = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::from_bytes(&key_bytes).unwrap());
            qa2_push_text(&mut saved, "old saved clip", None);
        }

        let mut st = State::new_locked_for_test(d.path().into(), c.path().into(), r.path().into());
        let shown_id = qa2_push_text(&mut st, "typed while locked", None);
        let before = st.revision();

        st.unlock_with_key(Key::from_bytes(&key_bytes).unwrap());

        let Reply::Item { item, .. } = st.handle(Request::GetItem { id: shown_id }) else { panic!() };
        assert!(
            item.text == "typed while locked" || st.revision() > before,
            "id {shown_id} now means {:?} and no change was announced (revision {before} -> {})",
            item.text,
            st.revision()
        );
    }

    /// Deleting a picture while the keyring is locked must remove its
    /// unencrypted copy too.
    #[test]
    fn qa2_delete_while_locked_must_remove_the_plaintext_image() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let mut st = State::new_locked_for_test(d.path().into(), c.path().into(), r.path().into());
        let img_in = r.path().join("incoming/secret.png");
        fs::write(&img_in, qa2_png_header(4, 4)).unwrap();
        let Reply::Pushed { id: Some(id), .. } = st.handle(Request::PushClip {
            mime: "image/png".into(),
            text: None,
            html: None,
            image_path: Some(img_in.to_string_lossy().into_owned()),
            source_app: "shot".into(),
            sensitive: false,
        }) else { panic!() };

        st.handle(Request::Delete { id });

        let left: Vec<String> = fs::read_dir(r.path().join("outgoing"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(left.is_empty(), "deleted picture is still on disk unencrypted: {left:?}");
    }

    /// A tiny file can claim to be an enormous picture; the window decodes
    /// every stored picture in full to draw its thumbnail.
    #[test]
    fn qa2_picture_claiming_gigabytes_of_pixels_must_be_refused() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let mut st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::random());
        let img_in = r.path().join("incoming/bomb.png");
        fs::write(&img_in, qa2_png_header(60_000, 60_000)).unwrap();
        let reply = st.handle(Request::PushClip {
            mime: "image/png".into(),
            text: None,
            html: None,
            image_path: Some(img_in.to_string_lossy().into_owned()),
            source_app: "web".into(),
            sensitive: false,
        });
        assert!(
            !matches!(reply, Reply::Pushed { id: Some(_), .. }),
            "stored a 24-byte file as a 60000x60000 picture (14 GB once decoded): {reply:?}"
        );
    }

    /// One bad value in the settings file must not switch "pause capture" off
    /// or drop the list of apps to ignore.
    #[test]
    fn qa2_one_bad_setting_must_not_reset_pause_and_ignored_apps() {
        let c = tempfile::tempdir().unwrap();
        fs::write(
            c.path().join("settings.json"),
            br#"{"paused": true, "ignored_apps": ["mybank"], "max_age_days": -5}"#,
        )
        .unwrap();
        let s = load_settings(&c.path().to_path_buf());
        assert!(s.paused, "capture was paused on disk but is running again after load");
        assert_eq!(s.ignored_apps, vec!["mybank".to_string()]);
    }

    /// Settings read from disk get none of the limits applied to settings
    /// changed in the app.
    #[test]
    fn qa2_settings_file_values_must_be_clamped_on_load() {
        let c = tempfile::tempdir().unwrap();
        fs::write(c.path().join("settings.json"), br#"{"panel_opacity": 0.0, "max_image_mb": 999999}"#).unwrap();
        let s = load_settings(&c.path().to_path_buf());
        assert!(s.panel_opacity >= 0.3, "panel opacity {} makes the window invisible", s.panel_opacity);
        assert!(s.max_image_mb <= 100, "picture size cap is {} MB", s.max_image_mb);
    }

    /// Copying the same words again as plain text must not keep the
    /// formatting from an earlier copy.
    #[test]
    fn qa2_plain_recopy_must_drop_formatting_from_an_earlier_copy() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let mut st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::random());
        qa2_push_text(&mut st, "Hello", Some("<b style=\"font-size:40px\">Hello</b>"));
        let id = qa2_push_text(&mut st, "Hello", None);
        let Reply::Item { item, .. } = st.handle(Request::GetItem { id }) else { panic!() };
        assert_eq!(item.html, None, "plain copy still pastes with the old formatting");
    }

    /// Every small change rewrites and re-encrypts the whole history while
    /// holding the lock the window waits on. Run with --release.
    #[test]
    #[cfg_attr(debug_assertions, ignore = "timing test: run with --release")]
    fn qa2_small_changes_must_stay_fast_with_large_clips_in_history() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let mut st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::random());
        let small = qa2_push_text(&mut st, "small note", None);
        for i in 0..16 {
            let mut big = format!("big clip {i} ");
            big.push_str(&"lorem ipsum ".repeat((MAX_TEXT_BYTES - 64) / 12));
            qa2_push_text(&mut st, &big, None);
        }
        let t = std::time::Instant::now();
        st.handle(Request::TogglePin { id: small });
        let pin_ms = t.elapsed().as_millis();
        let t = std::time::Instant::now();
        st.handle(Request::List { query: "zebra".into(), filter: FilterKind::All, limit: 120 });
        let search_ms = t.elapsed().as_millis();
        assert!(
            pin_ms < 150 && search_ms < 150,
            "with 16 large clips (64 MB): pinning one small clip took {pin_ms} ms, one search keystroke took {search_ms} ms"
        );
    }

    /// Long texts live in their own encrypted file; they must come back
    /// whole after a restart and be cleaned up when the clip is deleted.
    #[test]
    fn long_text_survives_restart_and_is_removed_with_its_clip() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let key_bytes = [9u8; 32];
        let long = format!("canary-start {} canary-end", "æøå lorem ".repeat(20_000));
        let id = {
            let mut st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::from_bytes(&key_bytes).unwrap());
            qa2_push_text(&mut st, "short one", None);
            qa2_push_text(&mut st, &long, None)
        };
        let vault_len = fs::metadata(d.path().join("vault.enc")).unwrap().len();
        assert!(vault_len < 8 * 1024, "vault still carries the long text ({vault_len} bytes)");
        for ent in fs::read_dir(d.path().join("blobs")).unwrap().flatten() {
            let raw = fs::read(ent.path()).unwrap();
            assert!(!raw.windows(12).any(|w| w == b"canary-start"), "long text stored unencrypted");
        }

        let mut st = State::new_locked_for_test(d.path().into(), c.path().into(), r.path().into());
        st.unlock_with_key(Key::from_bytes(&key_bytes).unwrap());
        let Reply::Item { item, .. } = st.handle(Request::GetItem { id }) else { panic!() };
        assert_eq!(item.text, long);

        st.handle(Request::Delete { id });
        assert_eq!(fs::read_dir(d.path().join("blobs")).unwrap().count(), 0, "long text file left behind");
    }

    #[test]
    fn missing_long_text_blob_can_be_restored_by_recopying() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let key_bytes = [12u8; 32];
        let long = "restore-me ".repeat(10_000);
        let id = {
            let mut st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::from_bytes(&key_bytes).unwrap());
            qa2_push_text(&mut st, &long, None)
        };

        // Simulate missing external text blob while vault.enc stays intact
        for ent in fs::read_dir(d.path().join("blobs")).unwrap().flatten() {
            fs::remove_file(ent.path()).unwrap();
        }

        let mut st = State::new_locked_for_test(d.path().into(), c.path().into(), r.path().into());
        st.unlock_with_key(Key::from_bytes(&key_bytes).unwrap());
        let Reply::Item { item: degraded, .. } = st.handle(Request::GetItem { id }) else { panic!() };
        assert_eq!(degraded.text, degraded.preview);

        // Re-copying the full text creates a fresh restored clip rather than deduping to preview
        let restored_id = qa2_push_text(&mut st, &long, None);
        let Reply::Item { item: restored, .. } = st.handle(Request::GetItem { id: restored_id }) else { panic!() };
        assert_eq!(restored.text, long);
    }

    #[test]
    fn pinned_items_stay_chronological_by_default_and_float_when_enabled() {
        assert!(!AppSettings::default().pin_to_top);
        let legacy: AppSettings = serde_json::from_str(r#"{"max_items": 250}"#).unwrap();
        assert!(!legacy.pin_to_top);

        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let mut st = State::new_for_test(d.path().into(), c.path().into(), r.path().into(), Key::random());

        let id_old = qa2_push_text(&mut st, "clip alpha old", None);
        let id_new = qa2_push_text(&mut st, "clip alpha new", None);
        // Ensure distinct recent timestamps even within the same second.
        let now = now_secs();
        st.items.iter_mut().find(|i| i.id == id_old).unwrap().used_at = now - 20;
        st.items.iter_mut().find(|i| i.id == id_new).unwrap().used_at = now - 10;

        st.handle(Request::TogglePin { id: id_old });

        let Reply::Items { items: all_default, .. } = st.handle(Request::List {
            query: String::new(),
            filter: FilterKind::All,
            limit: 50,
        }) else { panic!() };
        assert_eq!(
            all_default.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![id_new, id_old]
        );

        let Reply::Items { items: pinned_only, .. } = st.handle(Request::List {
            query: String::new(),
            filter: FilterKind::Pinned,
            limit: 50,
        }) else { panic!() };
        assert_eq!(pinned_only.iter().map(|i| i.id).collect::<Vec<_>>(), vec![id_old]);

        let Reply::Items { items: search_default, .. } = st.handle(Request::List {
            query: "clip".into(),
            filter: FilterKind::All,
            limit: 50,
        }) else { panic!() };
        assert_eq!(
            search_default.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![id_new, id_old]
        );

        let rev_before = st.revision;
        let mut s = AppSettings::default();
        s.pin_to_top = true;
        st.handle(Request::UpdateSettings { settings: s });
        assert!(st.revision > rev_before);

        let Reply::Items { items: all_top, .. } = st.handle(Request::List {
            query: String::new(),
            filter: FilterKind::All,
            limit: 50,
        }) else { panic!() };
        assert_eq!(
            all_top.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![id_old, id_new]
        );

        let Reply::Items { items: search_top, .. } = st.handle(Request::List {
            query: "clip".into(),
            filter: FilterKind::All,
            limit: 50,
        }) else { panic!() };
        assert_eq!(
            search_top.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![id_old, id_new]
        );
    }

    #[test]
    fn legacy_auto_paste_setting_migrates_cleanly_to_paste_mode() {
        assert_eq!(AppSettings::default().paste_mode, PasteMode::Smart);

        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().to_path_buf();

        fs::write(cfg.join("settings.json"), r#"{"auto_paste": true}"#).unwrap();
        assert_eq!(load_settings(&cfg).paste_mode, PasteMode::Smart);

        fs::write(cfg.join("settings.json"), r#"{"auto_paste": false}"#).unwrap();
        assert_eq!(load_settings(&cfg).paste_mode, PasteMode::CopyOnly);

        fs::write(
            cfg.join("settings.json"),
            r#"{"auto_paste": false, "paste_mode": "always"}"#,
        )
        .unwrap();
        assert_eq!(load_settings(&cfg).paste_mode, PasteMode::Always);
    }
}
