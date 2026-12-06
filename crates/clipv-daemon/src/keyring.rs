use crate::store::Key;
use std::collections::HashMap;
use zbus::blocking::Connection;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zeroize::Zeroize;

const SVC: &str = "org.freedesktop.secrets";
const PATH: &str = "/org/freedesktop/secrets";
const I_SVC: &str = "org.freedesktop.Secret.Service";
const I_COL: &str = "org.freedesktop.Secret.Collection";
const I_ITEM: &str = "org.freedesktop.Secret.Item";
const DEFAULT_COLLECTION: &str = "/org/freedesktop/secrets/aliases/default";
const PURPOSE_VAULT: &str = "vault-key";
const PURPOSE_SYNC: &str = "sync-key";

pub enum KeyState {
    Ready(Key),
    Locked,
    Unavailable(String),
}

type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

fn attrs(purpose: &'static str) -> HashMap<&'static str, &'static str> {
    HashMap::from([("application", "clipv"), ("purpose", purpose)])
}

#[cfg(debug_assertions)]
fn parse_hex_key(hex: &str) -> KeyState {
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .filter_map(|i| hex.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok()))
        .collect();
    Key::from_bytes(&bytes).map_or(KeyState::Unavailable("bad test key".into()), KeyState::Ready)
}

pub fn get_or_create() -> KeyState {
    #[cfg(debug_assertions)]
    if let Ok(hex) = std::env::var("CLIPV_TEST_KEY") {
        return parse_hex_key(&hex);
    }
    if std::env::var("CLIPV_KEYRING").as_deref() == Ok("off") {
        return KeyState::Unavailable("keyring disabled".into());
    }
    match try_key(PURPOSE_VAULT, "ClipV encrypted clipboard key", true) {
        Ok(s) => s,
        Err(e) => KeyState::Unavailable(e.to_string()),
    }
}

pub fn get_sync_key() -> KeyState {
    #[cfg(debug_assertions)]
    if let Ok(hex) = std::env::var("CLIPV_TEST_SYNC_KEY") {
        return parse_hex_key(&hex);
    }
    if std::env::var("CLIPV_KEYRING").as_deref() == Ok("off") {
        return KeyState::Unavailable("keyring disabled".into());
    }
    match try_key(PURPOSE_SYNC, "ClipV pinned sync key", false) {
        Ok(s) => s,
        Err(e) => KeyState::Unavailable(e.to_string()),
    }
}

pub fn get_or_create_sync_key() -> KeyState {
    #[cfg(debug_assertions)]
    if let Ok(hex) = std::env::var("CLIPV_TEST_SYNC_KEY") {
        return parse_hex_key(&hex);
    }
    if std::env::var("CLIPV_KEYRING").as_deref() == Ok("off") {
        return KeyState::Unavailable("keyring disabled".into());
    }
    match try_key(PURPOSE_SYNC, "ClipV pinned sync key", true) {
        Ok(s) => s,
        Err(e) => KeyState::Unavailable(e.to_string()),
    }
}

pub fn set_sync_key(key: &Key) -> Result<(), String> {
    if std::env::var("CLIPV_KEYRING").as_deref() == Ok("off") {
        return Err("keyring disabled".into());
    }
    try_store_key(PURPOSE_SYNC, "ClipV pinned sync key", key).map_err(|e| e.to_string())
}

pub fn delete_sync_key() -> Result<(), String> {
    if std::env::var("CLIPV_KEYRING").as_deref() == Ok("off") {
        return Ok(());
    }
    try_delete_key(PURPOSE_SYNC).map_err(|e| e.to_string())
}

fn try_key(purpose: &'static str, label: &'static str, create_if_missing: bool) -> zbus::Result<KeyState> {
    let conn = Connection::session()?;
    let reply = conn.call_method(Some(SVC), PATH, Some(I_SVC), "OpenSession", &("plain", Value::from("")))?;
    let (_out, session): (OwnedValue, OwnedObjectPath) = reply.body().deserialize()?;
    let result = with_session(&conn, &session, purpose, label, create_if_missing);
    let _ = conn.call_method(Some(SVC), session.as_str(), Some("org.freedesktop.Secret.Session"), "Close", &());
    result
}

fn with_session(
    conn: &Connection,
    session: &OwnedObjectPath,
    purpose: &'static str,
    label: &'static str,
    create_if_missing: bool,
) -> zbus::Result<KeyState> {
    let reply = conn.call_method(Some(SVC), PATH, Some(I_SVC), "SearchItems", &(attrs(purpose),))?;
    let (unlocked, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = reply.body().deserialize()?;

    if let Some(item) = unlocked.first() {
        let reply = conn.call_method(Some(SVC), PATH, Some(I_SVC), "GetSecrets", &(vec![item.clone()], session))?;
        let mut secrets: HashMap<OwnedObjectPath, Secret> = reply.body().deserialize()?;
        if let Some((_, _, mut value, _)) = secrets.remove(item) {
            let key = Key::from_bytes(&value);
            value.zeroize();
            if let Some(k) = key {
                return Ok(KeyState::Ready(k));
            }
        }
        return Ok(KeyState::Unavailable("key in keyring has unexpected length".into()));
    }
    if !locked.is_empty() {
        return Ok(KeyState::Locked);
    }

    if !create_if_missing {
        return Ok(KeyState::Unavailable("not paired".into()));
    }

    let reply = conn.call_method(
        Some(SVC),
        DEFAULT_COLLECTION,
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &(I_COL, "Locked"),
    )?;
    let v: OwnedValue = reply.body().deserialize()?;
    if bool::try_from(v).unwrap_or(true) {
        return Ok(KeyState::Locked);
    }

    let key = Key::random();
    create_item(conn, session, purpose, label, &key).map(|locked_prompt| {
        if locked_prompt {
            KeyState::Locked
        } else {
            KeyState::Ready(key)
        }
    })
}

fn try_store_key(purpose: &'static str, label: &'static str, key: &Key) -> zbus::Result<()> {
    let conn = Connection::session()?;
    let reply = conn.call_method(Some(SVC), PATH, Some(I_SVC), "OpenSession", &("plain", Value::from("")))?;
    let (_out, session): (OwnedValue, OwnedObjectPath) = reply.body().deserialize()?;
    let res = (|| {
        let reply = conn.call_method(
            Some(SVC),
            DEFAULT_COLLECTION,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(I_COL, "Locked"),
        )?;
        let v: OwnedValue = reply.body().deserialize()?;
        if bool::try_from(v).unwrap_or(true) {
            return Err(zbus::Error::Failure("keyring is locked".into()));
        }
        let prompt_locked = create_item(&conn, &session, purpose, label, key)?;
        if prompt_locked {
            return Err(zbus::Error::Failure("keyring requires unlock prompt".into()));
        }
        Ok(())
    })();
    let _ = conn.call_method(Some(SVC), session.as_str(), Some("org.freedesktop.Secret.Session"), "Close", &());
    res
}

fn try_delete_key(purpose: &'static str) -> zbus::Result<()> {
    let conn = Connection::session()?;
    let reply = conn.call_method(Some(SVC), PATH, Some(I_SVC), "SearchItems", &(attrs(purpose),))?;
    let (unlocked, _locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = reply.body().deserialize()?;
    for item in unlocked {
        let _ = conn.call_method(Some(SVC), item.as_str(), Some(I_ITEM), "Delete", &());
    }
    Ok(())
}

fn create_item(
    conn: &Connection,
    session: &OwnedObjectPath,
    purpose: &'static str,
    label: &'static str,
    key: &Key,
) -> zbus::Result<bool> {
    let attr_map: HashMap<String, String> =
        attrs(purpose).into_iter().map(|(k, v)| (k.into(), v.into())).collect();
    let props: HashMap<&str, Value> = HashMap::from([
        ("org.freedesktop.Secret.Item.Label", Value::from(label)),
        ("org.freedesktop.Secret.Item.Attributes", Value::from(attr_map)),
    ]);
    let secret: (ObjectPath, Vec<u8>, Vec<u8>, &str) =
        (session.as_ref(), Vec::new(), key.bytes().to_vec(), "application/octet-stream");
    let reply = conn.call_method(
        Some(SVC),
        DEFAULT_COLLECTION,
        Some(I_COL),
        "CreateItem",
        &(props, secret, true),
    )?;
    let (_item, prompt): (OwnedObjectPath, OwnedObjectPath) = reply.body().deserialize()?;
    Ok(prompt.as_str() != "/")
}
