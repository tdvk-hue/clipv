use crate::store::Key;
use std::collections::HashMap;
use zbus::blocking::Connection;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zeroize::Zeroize;

const SVC: &str = "org.freedesktop.secrets";
const PATH: &str = "/org/freedesktop/secrets";
const I_SVC: &str = "org.freedesktop.Secret.Service";
const I_COL: &str = "org.freedesktop.Secret.Collection";
const DEFAULT_COLLECTION: &str = "/org/freedesktop/secrets/aliases/default";

pub enum KeyState {
    Ready(Key),
    Locked,
    Unavailable(String),
}

type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

fn attrs() -> HashMap<&'static str, &'static str> {
    HashMap::from([("application", "clipv"), ("purpose", "vault-key")])
}

pub fn get_or_create() -> KeyState {
    #[cfg(debug_assertions)]
    if let Ok(hex) = std::env::var("CLIPV_TEST_KEY") {
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .filter_map(|i| hex.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok()))
            .collect();
        return Key::from_bytes(&bytes).map_or(KeyState::Unavailable("bad test key".into()), KeyState::Ready);
    }
    if std::env::var("CLIPV_KEYRING").as_deref() == Ok("off") {
        return KeyState::Unavailable("keyring disabled".into());
    }
    match try_get_or_create() {
        Ok(s) => s,
        Err(e) => KeyState::Unavailable(e.to_string()),
    }
}

fn try_get_or_create() -> zbus::Result<KeyState> {
    let conn = Connection::session()?;
    let reply = conn.call_method(Some(SVC), PATH, Some(I_SVC), "OpenSession", &("plain", Value::from("")))?;
    let (_out, session): (OwnedValue, OwnedObjectPath) = reply.body().deserialize()?;
    let result = with_session(&conn, &session);
    let _ = conn.call_method(Some(SVC), session.as_str(), Some("org.freedesktop.Secret.Session"), "Close", &());
    result
}

fn with_session(conn: &Connection, session: &OwnedObjectPath) -> zbus::Result<KeyState> {
    let reply = conn.call_method(Some(SVC), PATH, Some(I_SVC), "SearchItems", &(attrs(),))?;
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
    let attr_map: HashMap<String, String> = attrs().into_iter().map(|(k, v)| (k.into(), v.into())).collect();
    let props: HashMap<&str, Value> = HashMap::from([
        ("org.freedesktop.Secret.Item.Label", Value::from("ClipV encrypted clipboard key")),
        ("org.freedesktop.Secret.Item.Attributes", Value::from(attr_map)),
    ]);
    let secret: (ObjectPath, Vec<u8>, Vec<u8>, &str) =
        (session.as_ref(), Vec::new(), key.bytes().to_vec(), "application/octet-stream");
    let reply = conn.call_method(Some(SVC), DEFAULT_COLLECTION, Some(I_COL), "CreateItem", &(props, secret, true))?;
    let (_item, prompt): (OwnedObjectPath, OwnedObjectPath) = reply.body().deserialize()?;
    if prompt.as_str() != "/" {
        return Ok(KeyState::Locked);
    }
    Ok(KeyState::Ready(key))
}
