use crate::types::{
    AppSettings, ClipId, ClipItem, FilterKind, StatusInfo, SyncStatusInfo, TagColor,
};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

pub fn runtime_dir() -> PathBuf {
    if let Ok(p) = std::env::var("CLIPV_RUNTIME_DIR") {
        return PathBuf::from(p);
    }
    if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR") {
        return PathBuf::from(xdg).join("clipv");
    }
    PathBuf::from("/tmp/clipv")
}

pub fn socket_path() -> PathBuf {
    runtime_dir().join("daemon.sock")
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Ping,
    Status,
    GetSettings,
    UpdateSettings {
        settings: AppSettings,
    },
    PushClip {
        mime: String,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        html: Option<String>,
        #[serde(default)]
        image_path: Option<String>,
        #[serde(default)]
        source_app: String,
        #[serde(default)]
        sensitive: bool,
    },
    List {
        #[serde(default)]
        query: String,
        #[serde(default)]
        filter: FilterKind,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    GetItem {
        id: ClipId,
    },
    Touch {
        id: ClipId,
    },
    TogglePin {
        id: ClipId,
    },
    SetTag {
        id: ClipId,
        tag: Option<TagColor>,
    },
    UpdateText {
        id: ClipId,
        text: String,
    },
    Delete {
        id: ClipId,
    },
    ClearUnpinned,
    WipeAll,
    GetSyncStatus,
    GetPairingCode,
    ApplyPairingCode {
        code: String,
    },
    SyncNow,
    ResetSyncKey,
    Subscribe,
}

fn default_limit() -> usize {
    120
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "ok", rename_all = "snake_case")]
pub enum Reply {
    Pong,
    Ack,
    Status(StatusInfo),
    Settings(AppSettings),
    Pushed {
        id: Option<ClipId>,
        ignored: bool,
    },
    Items {
        items: Vec<ClipItem>,
        total: usize,
        pinned_total: usize,
    },
    Item {
        item: ClipItem,
        #[serde(default)]
        image_file: Option<String>,
    },
    Changed {
        version: u64,
    },
    SyncStatus(SyncStatusInfo),
    PairingCode {
        code: String,
    },
    Error {
        message: String,
    },
}

pub struct Subscription {
    reader: BufReader<UnixStream>,
}

impl Subscription {
    pub fn next_version(&mut self) -> io::Result<Option<u64>> {
        let mut line = String::new();
        let n = self.reader.read_line(&mut line)?;
        if n == 0 {
            return Ok(None);
        }
        match serde_json::from_str::<Reply>(line.trim()).map_err(io::Error::other)? {
            Reply::Changed { version } => Ok(Some(version)),
            _ => Ok(Some(0)),
        }
    }
}

pub struct Client {
    stream: UnixStream,
}

impl Client {
    pub fn connect() -> io::Result<Self> {
        let stream = UnixStream::connect(socket_path())?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        Ok(Self { stream })
    }

    pub fn subscribe() -> io::Result<Subscription> {
        let mut stream = UnixStream::connect(socket_path())?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        stream.set_read_timeout(None)?;
        let mut line = serde_json::to_string(&Request::Subscribe).map_err(io::Error::other)?;
        line.push('\n');
        stream.write_all(line.as_bytes())?;
        stream.flush()?;
        Ok(Subscription {
            reader: BufReader::new(stream),
        })
    }

    pub fn call(&mut self, req: &Request) -> io::Result<Reply> {
        let mut line = serde_json::to_string(req).map_err(io::Error::other)?;
        line.push('\n');
        self.stream.write_all(line.as_bytes())?;
        self.stream.flush()?;

        let mut reader = BufReader::new(&self.stream);
        let mut resp = String::new();
        let n = reader.read_line(&mut resp)?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "daemon closed socket"));
        }
        serde_json::from_str(&resp).map_err(io::Error::other)
    }
}
