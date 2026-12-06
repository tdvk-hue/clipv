use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use clipv_proto::{ClipItem, SyncTombstone};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use zeroize::{Zeroize, Zeroizing};

const MAGIC: &[u8; 4] = b"CLPV";
const BLOB_MAGIC: &[u8; 4] = b"CLPB";
const NONCE_LEN: usize = 24;
pub const VAULT_VERSION: u32 = 1;

pub struct Key(Zeroizing<[u8; 32]>);

impl Key {
    pub fn random() -> Key {
        let mut k = Zeroizing::new([0u8; 32]);
        getrandom::getrandom(&mut k[..]).expect("kernel random source");
        Key(k)
    }

    pub fn from_bytes(b: &[u8]) -> Option<Key> {
        let arr: [u8; 32] = b.try_into().ok()?;
        Some(Key(Zeroizing::new(arr)))
    }

    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

#[derive(Serialize, Deserialize, Default)]
pub struct VaultSnapshot {
    pub version: u32,
    pub next_id: u64,
    pub items: Vec<ClipItem>,
    #[serde(default)]
    pub sync_tombstones: Vec<SyncTombstone>,
}

pub fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
    }
    let tmp = path.with_extension("tmp");
    let mut f = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn encrypt_with_aad(key: &Key, aad: &[u8; 4], plaintext: &[u8]) -> Vec<u8> {
    let cipher = XChaCha20Poly1305::new(key.bytes().into());
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::getrandom(&mut nonce).expect("kernel random source");
    let ct = cipher
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plaintext, aad })
        .expect("encryption cannot fail for in-memory buffers");
    let mut out = Vec::with_capacity(4 + NONCE_LEN + ct.len());
    out.extend_from_slice(aad);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    out
}

pub fn decrypt_with_aad(key: &Key, aad: &[u8; 4], data: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    if data.len() < 4 + NONCE_LEN || &data[..4] != aad {
        return None;
    }
    let cipher = XChaCha20Poly1305::new(key.bytes().into());
    let nonce = XNonce::from_slice(&data[4..4 + NONCE_LEN]);
    cipher
        .decrypt(nonce, Payload { msg: &data[4 + NONCE_LEN..], aad })
        .ok()
        .map(Zeroizing::new)
}

/// Text clips larger than this are kept in their own encrypted file next to
/// the vault, so the vault itself stays small and every pin, tag or new copy
/// does not have to re-encrypt megabytes of old text.
pub const EXTERNAL_TEXT_BYTES: usize = 64 * 1024;

pub fn text_blob_id(hash: &str) -> String {
    format!("t-{hash}")
}

fn blobs_dir(vault_path: &Path) -> std::path::PathBuf {
    vault_path.parent().unwrap_or(Path::new(".")).join("blobs")
}

#[derive(Serialize)]
struct StoredItemRef<'a> {
    #[serde(flatten)]
    item: std::borrow::Cow<'a, ClipItem>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    text_ext: bool,
}

fn slice_is_empty(s: &[SyncTombstone]) -> bool {
    s.is_empty()
}

#[derive(Serialize)]
struct StoredSnapshotRef<'a> {
    version: u32,
    next_id: u64,
    items: Vec<StoredItemRef<'a>>,
    #[serde(skip_serializing_if = "slice_is_empty")]
    sync_tombstones: &'a [SyncTombstone],
}

#[derive(Deserialize)]
struct StoredItem {
    #[serde(flatten)]
    item: ClipItem,
    #[serde(default)]
    text_ext: bool,
}

#[derive(Deserialize)]
struct StoredSnapshot {
    version: u32,
    next_id: u64,
    items: Vec<StoredItem>,
    #[serde(default)]
    sync_tombstones: Vec<SyncTombstone>,
}

#[cfg(test)]
pub fn save_vault(path: &Path, key: &Key, snap: &VaultSnapshot) -> io::Result<()> {
    save_items(path, key, snap.next_id, &snap.items, &snap.sync_tombstones)
}

pub fn save_items(
    path: &Path,
    key: &Key,
    next_id: u64,
    items: &[ClipItem],
    sync_tombstones: &[SyncTombstone],
) -> io::Result<()> {
    let blobs = blobs_dir(path);
    let mut stored = Vec::with_capacity(items.len());
    for it in items {
        if it.text.len() > EXTERNAL_TEXT_BYTES {
            let blob_path = blobs.join(format!("{}.enc", text_blob_id(&it.hash)));
            // Named after the text's own hash, so an existing file is already right.
            if !blob_path.exists() {
                save_blob(&blob_path, key, it.text.as_bytes())?;
            }
            let slim = ClipItem {
                id: it.id,
                hash: it.hash.clone(),
                kind: it.kind.clone(),
                text: String::new(),
                preview: it.preview.clone(),
                html: it.html.clone(),
                mime: it.mime.clone(),
                source_app: it.source_app.clone(),
                created_at: it.created_at,
                used_at: it.used_at,
                pinned: it.pinned,
                pin_updated_at: it.pin_updated_at,
                tag: it.tag,
            };
            stored.push(StoredItemRef { item: std::borrow::Cow::Owned(slim), text_ext: true });
        } else {
            stored.push(StoredItemRef { item: std::borrow::Cow::Borrowed(it), text_ext: false });
        }
    }
    let snap = StoredSnapshotRef {
        version: VAULT_VERSION,
        next_id,
        items: stored,
        sync_tombstones,
    };
    let mut plain = serde_json::to_vec(&snap).map_err(io::Error::other)?;
    let enc = encrypt_with_aad(key, MAGIC, &plain);
    plain.zeroize();
    write_private(path, &enc)
}

pub enum Loaded {
    Missing,
    Unreadable,
    Ok(VaultSnapshot),
}

pub fn load_vault(path: &Path, key: &Key) -> Loaded {
    let data = match fs::read(path) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Loaded::Missing,
        Err(_) => return Loaded::Unreadable,
    };
    let Some(plain) = decrypt_with_aad(key, MAGIC, &data) else {
        return Loaded::Unreadable;
    };
    let stored = match serde_json::from_slice::<StoredSnapshot>(&plain) {
        Ok(s) if s.version == VAULT_VERSION => s,
        _ => return Loaded::Unreadable,
    };
    let blobs = blobs_dir(path);
    let mut items = Vec::with_capacity(stored.items.len());
    for StoredItem { mut item, text_ext } in stored.items {
        if text_ext {
            let blob_path = blobs.join(format!("{}.enc", text_blob_id(&item.hash)));
            match load_blob(&blob_path, key).and_then(|b| String::from_utf8(b.to_vec()).ok()) {
                Some(text) => item.text = text,
                None => {
                    // The long text is gone; keep the clip with its preview and
                    // re-hash the preview so re-copying the full text restores it.
                    eprintln!("clipvd: long text of clip {} could not be read; keeping its preview", item.id);
                    item.text = item.preview.clone();
                    item.hash = clipv_proto::sha256_hex(item.text.as_bytes());
                }
            }
        }
        items.push(item);
    }
    Loaded::Ok(VaultSnapshot {
        version: stored.version,
        next_id: stored.next_id,
        items,
        sync_tombstones: stored.sync_tombstones,
    })
}

pub fn save_blob(path: &Path, key: &Key, plain_bytes: &[u8]) -> io::Result<()> {
    let enc = encrypt_with_aad(key, BLOB_MAGIC, plain_bytes);
    write_private(path, &enc)
}

pub fn load_blob(path: &Path, key: &Key) -> Option<Zeroizing<Vec<u8>>> {
    let data = fs::read(path).ok()?;
    decrypt_with_aad(key, BLOB_MAGIC, &data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_roundtrip_and_tamper_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.enc");
        let k = Key::random();
        let mut snap = VaultSnapshot {
            version: VAULT_VERSION,
            next_id: 2,
            items: vec![ClipItem {
                id: 1,
                hash: "abc".into(),
                kind: clipv_proto::ClipKind::Text { chars: 12, words: 2, lines: 1 },
                text: "canary secret".into(),
                preview: "canary secret".into(),
                html: None,
                mime: "text/plain".into(),
                source_app: "firefox".into(),
                created_at: 100,
                used_at: 100,
                pinned: true,
                pin_updated_at: 100,
                tag: Some(clipv_proto::TagColor::Blue),
            }],
            sync_tombstones: Vec::new(),
        };
        save_vault(&path, &k, &snap).unwrap();
        snap.items.clear();

        let raw = fs::read(&path).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"canary"));

        match load_vault(&path, &k) {
            Loaded::Ok(loaded) => {
                assert_eq!(loaded.items.len(), 1);
                assert_eq!(loaded.items[0].text, "canary secret");
                assert!(loaded.items[0].pinned);
            }
            _ => panic!("expected Ok"),
        }

        // Tamper one byte
        let mut bad = raw.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        fs::write(&path, &bad).unwrap();
        assert!(matches!(load_vault(&path, &k), Loaded::Unreadable));

        // Wrong key
        fs::write(&path, &raw).unwrap();
        assert!(matches!(load_vault(&path, &Key::random()), Loaded::Unreadable));
    }

    #[test]
    fn blob_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("blob.enc");
        let k = Key::random();
        save_blob(&p, &k, b"png-bytes-canary").unwrap();
        let raw = fs::read(&p).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"canary"));
        assert_eq!(&load_blob(&p, &k).unwrap()[..], b"png-bytes-canary");
        assert!(load_blob(&p, &Key::random()).is_none());
    }
}
