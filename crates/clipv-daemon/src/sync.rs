use crate::keyring::{self, KeyState};
use crate::server::{Subscribers, broadcast_change};
use crate::state::{State, now_ms};
use crate::store::Key;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use clipv_proto::ipc::Reply;
use clipv_proto::sync_code::{format_pairing_code, parse_pairing_code};
use clipv_proto::{DEFAULT_SYNC_PORT, SyncRole, SyncStatusInfo, SyncTombstone, TagColor};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use zeroize::Zeroizing;

const MAX_SYNC_FRAME_BYTES: usize = 32 * 1024 * 1024;
const SYNC_POLL_SECS: u64 = 20;
const MAX_ACTIVE_PEERS: usize = 4;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SyncPinRecord {
    pub hash: String,
    pub mime: String,
    pub text: String,
    #[serde(default)]
    pub html: Option<String>,
    #[serde(default)]
    pub source_app: String,
    pub created_at: u64,
    pub used_at: u64,
    pub pin_updated_at: u64,
    #[serde(default)]
    pub tag: Option<TagColor>,
    #[serde(default)]
    pub is_image: bool,
    #[serde(default)]
    pub image_b64: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SyncBundle {
    pub pins: Vec<SyncPinRecord>,
    #[serde(default)]
    pub tombstones: Vec<SyncTombstone>,
}

#[derive(Serialize, Deserialize, Debug)]
struct SyncCheck {
    digest: String,
    have_image_hashes: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SyncCheckReply {
    InSync,
    NeedFull { have_image_hashes: Vec<String> },
}

fn aad_for(prefix: &[u8; 4], chal: &[u8; 24]) -> [u8; 28] {
    let mut aad = [0u8; 28];
    aad[..4].copy_from_slice(prefix);
    aad[4..].copy_from_slice(chal);
    aad
}

fn send_encrypted<T: Serialize>(
    stream: &mut TcpStream,
    key: &Key,
    prefix: &[u8; 4],
    chal: &[u8; 24],
    msg: &T,
) -> io::Result<()> {
    let plain = Zeroizing::new(serde_json::to_vec(msg).map_err(io::Error::other)?);
    let cipher = XChaCha20Poly1305::new(key.bytes().into());
    let mut nonce = [0u8; 24];
    getrandom::getrandom(&mut nonce).map_err(|_| io::Error::other("random nonce failed"))?;
    let aad = aad_for(prefix, chal);
    let ct = cipher
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: &plain, aad: &aad })
        .map_err(|_| io::Error::other("sync encryption failed"))?;
    let total_len = 24usize
        .checked_add(ct.len())
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "frame too large"))?;
    if (total_len as usize) > MAX_SYNC_FRAME_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "frame exceeds 32 MiB limit"));
    }
    stream.write_all(&total_len.to_be_bytes())?;
    stream.write_all(&nonce)?;
    stream.write_all(&ct)?;
    stream.flush()
}

fn recv_encrypted<T: DeserializeOwned>(
    stream: &mut TcpStream,
    key: &Key,
    prefix: &[u8; 4],
    chal: &[u8; 24],
) -> io::Result<T> {
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf)?;
    let total_len = u32::from_be_bytes(len_buf) as usize;
    if total_len < 24 || total_len > MAX_SYNC_FRAME_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid sync frame length"));
    }
    let mut nonce = [0u8; 24];
    stream.read_exact(&mut nonce)?;
    let mut ct = vec![0u8; total_len - 24];
    stream.read_exact(&mut ct)?;

    let cipher = XChaCha20Poly1305::new(key.bytes().into());
    let aad = aad_for(prefix, chal);
    let plain = Zeroizing::new(
        cipher
            .decrypt(XNonce::from_slice(&nonce), Payload { msg: &ct, aad: &aad })
            .map_err(|_| io::Error::new(io::ErrorKind::PermissionDenied, "sync authentication failed"))?,
    );
    serde_json::from_slice::<T>(&plain).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn is_tailscale_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 100 && (o[1] & 0b1100_0000) == 64
}

pub fn detect_tailscale_ipv4() -> Option<String> {
    let out = Command::new("tailscale").args(["ip", "-4"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let txt = String::from_utf8_lossy(&out.stdout);
    for line in txt.lines() {
        let trimmed = line.trim();
        if let Ok(ip) = trimmed.parse::<Ipv4Addr>() {
            if is_tailscale_ipv4(ip) {
                return Some(ip.to_string());
            }
        }
    }
    None
}

fn resolve_sync_target(addr: &str, default_port: u16) -> Option<String> {
    let t = addr.trim();
    if t.is_empty() {
        return None;
    }
    if t.contains(':') {
        Some(t.to_string())
    } else {
        Some(format!("{t}:{default_port}"))
    }
}

pub fn handle_hub_connection(
    mut stream: TcpStream,
    state: &Arc<Mutex<State>>,
    key: &Key,
) -> io::Result<Option<u64>> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let mut chal = [0u8; 24];
    getrandom::getrandom(&mut chal).map_err(|_| io::Error::other("challenge random failed"))?;
    stream.write_all(&chal)?;
    stream.flush()?;

    let check: SyncCheck = recv_encrypted(&mut stream, key, b"CPS1", &chal)?;
    let (our_digest, our_image_hashes) = {
        let guard = state.lock().unwrap_or_else(|e| e.into_inner());
        guard.sync_digest_and_hashes()
    };

    if check.digest == our_digest {
        send_encrypted(&mut stream, key, b"CPS2", &chal, &SyncCheckReply::InSync)?;
        return Ok(None);
    }

    send_encrypted(
        &mut stream,
        key,
        b"CPS2",
        &chal,
        &SyncCheckReply::NeedFull {
            have_image_hashes: our_image_hashes,
        },
    )?;

    let client_bundle: SyncBundle = recv_encrypted(&mut stream, key, b"CPS3", &chal)?;
    let peer_have: HashSet<String> = check.have_image_hashes.into_iter().collect();

    let (merged_for_client, changed_rev) = {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        let changed = guard.merge_sync_bundle(client_bundle);
        let bundle = guard.export_sync_bundle(&peer_have);
        let rev = changed.then(|| guard.revision());
        (bundle, rev)
    };

    send_encrypted(&mut stream, key, b"CPS4", &chal, &merged_for_client)?;
    Ok(changed_rev)
}

pub fn run_client_sync_once(
    addr: &str,
    state: &Arc<Mutex<State>>,
    key: &Key,
) -> io::Result<Option<u64>> {
    let mut stream = TcpStream::connect(addr)?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let mut chal = [0u8; 24];
    stream.read_exact(&mut chal)?;

    let (digest, our_image_hashes) = {
        let guard = state.lock().unwrap_or_else(|e| e.into_inner());
        guard.sync_digest_and_hashes()
    };
    send_encrypted(
        &mut stream,
        key,
        b"CPS1",
        &chal,
        &SyncCheck {
            digest,
            have_image_hashes: our_image_hashes,
        },
    )?;

    let reply: SyncCheckReply = recv_encrypted(&mut stream, key, b"CPS2", &chal)?;
    match reply {
        SyncCheckReply::InSync => Ok(None),
        SyncCheckReply::NeedFull { have_image_hashes } => {
            let hub_have: HashSet<String> = have_image_hashes.into_iter().collect();
            let our_bundle = {
                let guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.export_sync_bundle(&hub_have)
            };
            send_encrypted(&mut stream, key, b"CPS3", &chal, &our_bundle)?;
            let hub_bundle: SyncBundle = recv_encrypted(&mut stream, key, b"CPS4", &chal)?;
            let changed_rev = {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.merge_sync_bundle(hub_bundle).then(|| guard.revision())
            };
            Ok(changed_rev)
        }
    }
}

#[derive(Default)]
struct SyncRuntime {
    last_sync_at: Option<u64>,
    last_error: Option<String>,
    listen_addr: Option<String>,
}

pub struct SyncManager {
    runtime: Mutex<SyncRuntime>,
    wake_state: Mutex<u64>,
    wake_cv: Condvar,
    stop: AtomicBool,
}

impl SyncManager {
    pub fn start(state: Arc<Mutex<State>>, subs: Subscribers) -> Arc<Self> {
        let mgr = Arc::new(Self {
            runtime: Mutex::new(SyncRuntime::default()),
            wake_state: Mutex::new(0),
            wake_cv: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let worker = Arc::clone(&mgr);
        if let Err(e) = std::thread::Builder::new()
            .name("clipv-sync".into())
            .spawn(move || worker.run_loop(state, subs))
        {
            eprintln!("clipvd: could not start sync thread: {e}");
        }
        mgr
    }

    pub fn notify(&self) {
        let mut seq = self.wake_state.lock().unwrap_or_else(|e| e.into_inner());
        *seq = seq.wrapping_add(1);
        self.wake_cv.notify_all();
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.notify();
    }

    pub fn status(&self, state: &Arc<Mutex<State>>) -> SyncStatusInfo {
        let (settings, pinned_count) = {
            let guard = state.lock().unwrap_or_else(|e| e.into_inner());
            (guard.settings(), guard.pinned_count())
        };
        let paired = matches!(keyring::get_sync_key(), KeyState::Ready(_));
        let rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        SyncStatusInfo {
            role: settings.sync_role,
            paired,
            listen_addr: rt.listen_addr.clone(),
            hub_addr: settings.sync_hub_addr,
            last_sync_at: rt.last_sync_at,
            last_error: rt.last_error.clone(),
            pinned_count,
        }
    }

    pub fn get_pairing_code(&self, state: &Arc<Mutex<State>>) -> Reply {
        let Some(ip) = detect_tailscale_ipv4() else {
            return Reply::Error {
                message: "Tailscale is not connected on this PC.".into(),
            };
        };
        let key = match keyring::get_or_create_sync_key() {
            KeyState::Ready(k) => k,
            KeyState::Locked => {
                return Reply::Error {
                    message: "Unlock your desktop keyring first.".into(),
                };
            }
            KeyState::Unavailable(e) => {
                return Reply::Error {
                    message: format!("Could not read Sync Key from keyring: {e}"),
                };
            }
        };
        let port = {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            let s = guard.set_sync_config(SyncRole::Hub, None, None);
            s.sync_port
        };
        self.notify();
        Reply::PairingCode {
            code: format_pairing_code(&ip, port, key.bytes()),
        }
    }

    pub fn apply_pairing_code(
        &self,
        state: &Arc<Mutex<State>>,
        subs: &Subscribers,
        code: &str,
    ) -> Reply {
        let (host, port, raw_key) = match parse_pairing_code(code) {
            Ok(v) => v,
            Err(e) => return Reply::Error { message: e },
        };
        let Some(key) = Key::from_bytes(&raw_key) else {
            return Reply::Error {
                message: "Invalid sync key".into(),
            };
        };
        if let Err(e) = keyring::set_sync_key(&key) {
            return Reply::Error {
                message: format!("Could not store Sync Key in keyring: {e}"),
            };
        }
        {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard.set_sync_config(SyncRole::Client, Some(format!("{host}:{port}")), Some(port));
        }
        self.try_client_sync_with_key(state, subs, &key);
        self.notify();
        Reply::SyncStatus(self.status(state))
    }

    pub fn sync_now(&self, state: &Arc<Mutex<State>>, subs: &Subscribers) -> Reply {
        let settings = state.lock().unwrap_or_else(|e| e.into_inner()).settings();
        if settings.sync_role == SyncRole::Client {
            match keyring::get_sync_key() {
                KeyState::Ready(k) => {
                    self.try_client_sync_with_key(state, subs, &k);
                }
                KeyState::Locked => {
                    self.set_error(Some("Keyring locked".into()));
                }
                KeyState::Unavailable(_) => {
                    self.set_error(Some("Not paired yet — paste pairing code from Hub".into()));
                }
            }
        }
        self.notify();
        Reply::SyncStatus(self.status(state))
    }

    pub fn reset_sync_key(&self, state: &Arc<Mutex<State>>) -> Reply {
        if let Err(e) = keyring::delete_sync_key() {
            return Reply::Error {
                message: format!("Could not remove old Sync Key: {e}"),
            };
        }
        let role = state.lock().unwrap_or_else(|e| e.into_inner()).settings().sync_role;
        if role == SyncRole::Hub {
            if let KeyState::Unavailable(e) = keyring::get_or_create_sync_key() {
                return Reply::Error {
                    message: format!("Could not create new Sync Key: {e}"),
                };
            }
        }
        {
            let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            rt.last_error = None;
            rt.last_sync_at = None;
        }
        self.notify();
        Reply::SyncStatus(self.status(state))
    }

    fn set_error(&self, err: Option<String>) {
        let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        rt.last_error = err;
    }

    fn mark_synced(&self) {
        let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        rt.last_sync_at = Some(now_ms() / 1000);
        rt.last_error = None;
    }

    fn try_client_sync_with_key(
        &self,
        state: &Arc<Mutex<State>>,
        subs: &Subscribers,
        key: &Key,
    ) {
        let settings = state.lock().unwrap_or_else(|e| e.into_inner()).settings();
        let Some(target) = resolve_sync_target(&settings.sync_hub_addr, settings.sync_port.max(1025)) else {
            self.set_error(Some("Enter or paste a pairing code from your Hub PC".into()));
            return;
        };
        match run_client_sync_once(&target, state, key) {
            Ok(changed_rev) => {
                if let Some(ver) = changed_rev {
                    broadcast_change(subs, ver);
                }
                self.mark_synced();
            }
            Err(e) => {
                let msg = if e.kind() == io::ErrorKind::PermissionDenied {
                    "Sync key mismatch — copy a fresh pairing code from Hub".into()
                } else {
                    "Hub offline or unreachable over Tailscale".into()
                };
                self.set_error(Some(msg));
            }
        }
    }

    fn wait_or_wake(&self, seen_seq: &mut u64, timeout: Duration) {
        let guard = self.wake_state.lock().unwrap_or_else(|e| e.into_inner());
        if *guard != *seen_seq || self.stop.load(Ordering::Relaxed) {
            *seen_seq = *guard;
            return;
        }
        let (guard, _) = self
            .wake_cv
            .wait_timeout(guard, timeout)
            .unwrap_or_else(|e| e.into_inner());
        *seen_seq = *guard;
    }

    fn run_loop(self: Arc<Self>, state: Arc<Mutex<State>>, subs: Subscribers) {
        let mut seen_seq = *self.wake_state.lock().unwrap_or_else(|e| e.into_inner());
        let mut listener: Option<(String, TcpListener)> = None;
        let active_peers = Arc::new(AtomicUsize::new(0));
        let mut last_client_poll = std::time::Instant::now()
            .checked_sub(Duration::from_secs(SYNC_POLL_SECS))
            .unwrap_or_else(std::time::Instant::now);
        let mut last_client_seq = u64::MAX;

        while !self.stop.load(Ordering::Relaxed) {
            let settings = state.lock().unwrap_or_else(|e| e.into_inner()).settings();
            match settings.sync_role {
                SyncRole::Off => {
                    if listener.take().is_some() {
                        let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
                        rt.listen_addr = None;
                        rt.last_error = None;
                    }
                    self.wait_or_wake(&mut seen_seq, Duration::from_secs(3600));
                }
                SyncRole::Hub => {
                    let Some(ip) = detect_tailscale_ipv4() else {
                        listener = None;
                        {
                            let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
                            rt.listen_addr = None;
                            rt.last_error = Some("Tailscale is not connected".into());
                        }
                        self.wait_or_wake(&mut seen_seq, Duration::from_secs(5));
                        continue;
                    };
                    let port = if settings.sync_port == 0 {
                        DEFAULT_SYNC_PORT
                    } else {
                        settings.sync_port.max(1025)
                    };
                    let want_addr = format!("{ip}:{port}");
                    if listener.as_ref().is_none_or(|(addr, _)| addr != &want_addr) {
                        listener = None;
                        match TcpListener::bind(&want_addr) {
                            Ok(l) => {
                                let _ = l.set_nonblocking(true);
                                listener = Some((want_addr.clone(), l));
                                let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
                                rt.listen_addr = Some(want_addr);
                                rt.last_error = None;
                            }
                            Err(e) => {
                                let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
                                rt.listen_addr = None;
                                rt.last_error = Some(format!("Cannot listen on {want_addr}: {e}"));
                                self.wait_or_wake(&mut seen_seq, Duration::from_secs(5));
                                continue;
                            }
                        }
                    }

                    if let Some((_, ref l)) = listener {
                        loop {
                            match l.accept() {
                                Ok((stream, _)) => {
                                    if active_peers.load(Ordering::Relaxed) >= MAX_ACTIVE_PEERS {
                                        drop(stream);
                                        continue;
                                    }
                                    let key = match keyring::get_or_create_sync_key() {
                                        KeyState::Ready(k) => k,
                                        KeyState::Locked => {
                                            self.set_error(Some("Desktop keyring is locked".into()));
                                            continue;
                                        }
                                        KeyState::Unavailable(e) => {
                                            self.set_error(Some(format!("Sync key unavailable: {e}")));
                                            continue;
                                        }
                                    };
                                    active_peers.fetch_add(1, Ordering::Relaxed);
                                    let st = Arc::clone(&state);
                                    let sb = Arc::clone(&subs);
                                    let mgr = Arc::clone(&self);
                                    let peers = Arc::clone(&active_peers);
                                    let _ = std::thread::Builder::new().spawn(move || {
                                        match handle_hub_connection(stream, &st, &key) {
                                            Ok(changed_rev) => {
                                                if let Some(ver) = changed_rev {
                                                    broadcast_change(&sb, ver);
                                                }
                                                mgr.mark_synced();
                                            }
                                            Err(e) => {
                                                let msg = if e.kind() == io::ErrorKind::PermissionDenied {
                                                    "Rejected peer with wrong sync key".into()
                                                } else {
                                                    format!("Peer sync failed: {e}")
                                                };
                                                mgr.set_error(Some(msg));
                                            }
                                        }
                                        peers.fetch_sub(1, Ordering::Relaxed);
                                    });
                                }
                                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                                Err(_) => break,
                            }
                        }
                    }
                    self.wait_or_wake(&mut seen_seq, Duration::from_millis(250));
                }
                SyncRole::Client => {
                    if listener.take().is_some() {
                        let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
                        rt.listen_addr = None;
                    }
                    let due = seen_seq != last_client_seq
                        || last_client_poll.elapsed() >= Duration::from_secs(SYNC_POLL_SECS);
                    if due {
                        last_client_seq = seen_seq;
                        last_client_poll = std::time::Instant::now();
                        match keyring::get_sync_key() {
                            KeyState::Ready(k) => self.try_client_sync_with_key(&state, &subs, &k),
                            KeyState::Locked => self.set_error(Some("Desktop keyring is locked".into())),
                            KeyState::Unavailable(_) => {
                                self.set_error(Some("Not paired yet — paste pairing code from Hub".into()));
                            }
                        }
                    }
                    let rem = Duration::from_secs(SYNC_POLL_SECS)
                        .saturating_sub(last_client_poll.elapsed());
                    self.wait_or_wake(&mut seen_seq, rem.max(Duration::from_millis(250)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::State;
    use clipv_proto::ipc::Request;
    use clipv_proto::{ClipKind, FilterKind};
    use std::fs;

    fn make_test_state(key: Key) -> (tempfile::TempDir, tempfile::TempDir, tempfile::TempDir, Arc<Mutex<State>>) {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let st = Arc::new(Mutex::new(State::new_for_test(
            d.path().into(),
            c.path().into(),
            r.path().into(),
            key,
        )));
        (d, c, r, st)
    }

    fn sync_round(hub: &Arc<Mutex<State>>, client: &Arc<Mutex<State>>, key_hub: &Key, key_client: &Key) -> io::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?.to_string();
        let hub_clone = Arc::clone(hub);
        let kh = Key::from_bytes(key_hub.bytes()).unwrap();
        let jh = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            handle_hub_connection(stream, &hub_clone, &kh)
        });
        let res = run_client_sync_once(&addr, client, key_client);
        let hub_res = jh.join().unwrap();
        res?;
        hub_res?;
        Ok(())
    }

    fn minimal_1x1_png() -> Vec<u8> {
        // Valid 1x1 RGBA PNG header + IHDR + IDAT + IEND
        vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0B, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x60, 0x00, 0x02, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4,
            0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ]
    }

    #[test]
    fn syncs_only_pinned_text_tags_html_and_images_and_respects_tombstones() {
        let sync_key = Key::random();
        let (_dh, _ch, _rh, hub) = make_test_state(Key::random());
        let (_dc, _cc, _rc, client) = make_test_state(Key::random());

        // Hub: 1 pinned text (HTML + Teal tag), 1 unpinned text
        let hub_pin_id = {
            let mut g = hub.lock().unwrap();
            let Reply::Pushed { id: Some(p_id), .. } = g.handle(Request::PushClip {
                mime: "text/plain".into(),
                text: Some("hub pinned note".into()),
                html: Some("<b>hub pinned note</b>".into()),
                image_path: None,
                source_app: "obsidian".into(),
                sensitive: false,
            }) else { panic!() };
            g.handle(Request::TogglePin { id: p_id });
            g.handle(Request::SetTag { id: p_id, tag: Some(TagColor::Teal) });
            g.handle(Request::PushClip {
                mime: "text/plain".into(),
                text: Some("hub unpinned private".into()),
                html: None,
                image_path: None,
                source_app: "firefox".into(),
                sensitive: false,
            });
            p_id
        };

        // Client: 1 pinned PNG image, 1 unpinned text
        {
            let mut g = client.lock().unwrap();
            let inc = _rc.path().join("incoming/test.png");
            fs::write(&inc, minimal_1x1_png()).unwrap();
            let Reply::Pushed { id: Some(img_id), .. } = g.handle(Request::PushClip {
                mime: "image/png".into(),
                text: None,
                html: None,
                image_path: Some(inc.to_string_lossy().into()),
                source_app: "snipv".into(),
                sensitive: false,
            }) else { panic!() };
            g.handle(Request::TogglePin { id: img_id });
            g.handle(Request::PushClip {
                mime: "text/plain".into(),
                text: Some("client unpinned secret".into()),
                html: None,
                image_path: None,
                source_app: "kitty".into(),
                sensitive: false,
            });
        }

        // Round 1: Hub and Client sync
        sync_round(&hub, &client, &sync_key, &sync_key).unwrap();

        // Hub should have its unpinned item + hub pinned + client pinned image (NOT client unpinned)
        {
            let mut g = hub.lock().unwrap();
            let Reply::Items { items, .. } = g.handle(Request::List {
                query: String::new(),
                filter: FilterKind::All,
                limit: 50,
            }) else { panic!() };
            assert!(items.iter().any(|i| i.text == "hub pinned note" && i.pinned));
            assert!(items.iter().any(|i| matches!(i.kind, ClipKind::Image { .. }) && i.pinned));
            assert!(items.iter().any(|i| i.text == "hub unpinned private" && !i.pinned));
            assert!(!items.iter().any(|i| i.text.contains("client unpinned")));

            // Verify pinned image actually decrypts cleanly on Hub
            let img_id = items.iter().find(|i| matches!(i.kind, ClipKind::Image { .. })).unwrap().id;
            let Reply::Item { image_file, .. } = g.handle(Request::GetItem { id: img_id }) else { panic!() };
            assert!(image_file.is_some());
            assert_eq!(fs::read(image_file.unwrap()).unwrap(), minimal_1x1_png());
        }

        // Client should have hub pinned (with HTML + Teal tag) + pinned image + client unpinned (NOT hub unpinned)
        {
            let mut g = client.lock().unwrap();
            let Reply::Items { items, .. } = g.handle(Request::List {
                query: String::new(),
                filter: FilterKind::All,
                limit: 50,
            }) else { panic!() };
            let copied = items.iter().find(|i| i.text == "hub pinned note").unwrap();
            assert!(copied.pinned);
            assert_eq!(copied.tag, Some(TagColor::Teal));
            let Reply::Item { item: full, .. } = g.handle(Request::GetItem { id: copied.id }) else { panic!() };
            assert_eq!(full.html.as_deref(), Some("<b>hub pinned note</b>"));
            assert!(!items.iter().any(|i| i.text.contains("hub unpinned")));
        }

        // Round 2: Already in sync -> fast InSync path changes nothing
        let hub_rev = hub.lock().unwrap().revision();
        let client_rev = client.lock().unwrap().revision();
        sync_round(&hub, &client, &sync_key, &sync_key).unwrap();
        assert_eq!(hub.lock().unwrap().revision(), hub_rev);
        assert_eq!(client.lock().unwrap().revision(), client_rev);

        // Round 3: Client unpins "hub pinned note" -> tombstone propagates to Hub cleanly (no zombie)
        {
            let mut g = client.lock().unwrap();
            let Reply::Items { items, .. } = g.handle(Request::List {
                query: String::new(),
                filter: FilterKind::Pinned,
                limit: 50,
            }) else { panic!() };
            let note_id = items.iter().find(|i| i.text == "hub pinned note").unwrap().id;
            g.handle(Request::TogglePin { id: note_id });
        }
        sync_round(&hub, &client, &sync_key, &sync_key).unwrap();
        {
            let mut g = hub.lock().unwrap();
            let Reply::Items { items, .. } = g.handle(Request::List {
                query: String::new(),
                filter: FilterKind::Pinned,
                limit: 50,
            }) else { panic!() };
            assert!(!items.iter().any(|i| i.id == hub_pin_id));
        }

        // Round 4: Hub re-pins "hub pinned note" -> newer pin beats tombstone on Client!
        hub.lock().unwrap().handle(Request::TogglePin { id: hub_pin_id });
        sync_round(&hub, &client, &sync_key, &sync_key).unwrap();
        {
            let mut g = client.lock().unwrap();
            let Reply::Items { items, .. } = g.handle(Request::List {
                query: String::new(),
                filter: FilterKind::Pinned,
                limit: 50,
            }) else { panic!() };
            assert!(items.iter().any(|i| i.text == "hub pinned note"));
        }
    }

    #[test]
    fn wrong_sync_key_is_rejected_and_editing_pinned_replaces_old_pin() {
        let key_hub = Key::random();
        let key_wrong = Key::random();
        let (_dh, _ch, _rh, hub) = make_test_state(Key::random());
        let (_dc, _cc, _rc, client) = make_test_state(Key::random());

        let hub_id = {
            let mut g = hub.lock().unwrap();
            let Reply::Pushed { id: Some(id), .. } = g.handle(Request::PushClip {
                mime: "text/plain".into(),
                text: Some("v1".into()),
                html: None,
                image_path: None,
                source_app: "notes".into(),
                sensitive: false,
            }) else { panic!() };
            g.handle(Request::TogglePin { id });
            id
        };

        // Wrong key fails authentication
        assert!(sync_round(&hub, &client, &key_hub, &key_wrong).is_err());
        assert_eq!(client.lock().unwrap().pinned_count(), 0);

        // Correct key syncs v1
        sync_round(&hub, &client, &key_hub, &key_hub).unwrap();
        assert_eq!(client.lock().unwrap().pinned_count(), 1);

        // Hub edits v1 -> v2 (records tombstone for v1, keeps pin on v2)
        hub.lock().unwrap().handle(Request::UpdateText { id: hub_id, text: "v2".into() });
        sync_round(&hub, &client, &key_hub, &key_hub).unwrap();

        let mut g = client.lock().unwrap();
        let Reply::Items { items, .. } = g.handle(Request::List {
            query: String::new(),
            filter: FilterKind::Pinned,
            limit: 50,
        }) else { panic!() };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].text, "v2");
    }

    #[test]
    fn tombstones_survive_vault_restart() {
        let d = tempfile::tempdir().unwrap();
        let c = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let vault_key_bytes = [77u8; 32];
        let sync_key = Key::random();

        {
            let mut st = State::new_for_test(
                d.path().into(),
                c.path().into(),
                r.path().into(),
                Key::from_bytes(&vault_key_bytes).unwrap(),
            );
            let Reply::Pushed { id: Some(id), .. } = st.handle(Request::PushClip {
                mime: "text/plain".into(),
                text: Some("short-lived pin".into()),
                html: None,
                image_path: None,
                source_app: "notes".into(),
                sensitive: false,
            }) else { panic!() };
            st.handle(Request::TogglePin { id });
            st.handle(Request::TogglePin { id });
        }

        // Reload State from disk with a locked/unlocked cycle
        let mut st_reloaded = State::new_locked_for_test(d.path().into(), c.path().into(), r.path().into());
        st_reloaded.unlock_with_key(Key::from_bytes(&vault_key_bytes).unwrap());

        // Peer still holding old pin tries to sync it back -> tombstone survived restart and blocks revival!
        let (_dp, _cp, _rp, peer) = make_test_state(Key::random());
        {
            let mut gp = peer.lock().unwrap();
            let Reply::Pushed { id: Some(pid), .. } = gp.handle(Request::PushClip {
                mime: "text/plain".into(),
                text: Some("short-lived pin".into()),
                html: None,
                image_path: None,
                source_app: "notes".into(),
                sensitive: false,
            }) else { panic!() };
            gp.handle(Request::TogglePin { id: pid });
            // Ensure peer's pin timestamp is strictly older than our saved tombstone
            gp.merge_sync_bundle(SyncBundle {
                pins: vec![],
                tombstones: vec![],
            });
        }
        // Explicitly set peer's pin timestamp older than current tombstone (1000)
        {
            let bundle = peer.lock().unwrap().export_sync_bundle(&HashSet::new());
            let mut aged = bundle;
            aged.pins[0].pin_updated_at = 1000;
            let changed = st_reloaded.merge_sync_bundle(aged);
            assert!(!changed);
            assert_eq!(st_reloaded.pinned_count(), 0);
        }
        let _ = sync_key;
    }
}
