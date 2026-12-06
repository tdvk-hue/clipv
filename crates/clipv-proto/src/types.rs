use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

pub type ClipId = u64;

/// 9 Copyous-inspired colored tags for organizing clips.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum TagColor {
    Red,
    Orange,
    Yellow,
    Green,
    Teal,
    Blue,
    Purple,
    Pink,
    Gray,
}

impl TagColor {
    pub const ALL: [TagColor; 9] = [
        TagColor::Red,
        TagColor::Orange,
        TagColor::Yellow,
        TagColor::Green,
        TagColor::Teal,
        TagColor::Blue,
        TagColor::Purple,
        TagColor::Pink,
        TagColor::Gray,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TagColor::Red => "Red",
            TagColor::Orange => "Orange",
            TagColor::Yellow => "Yellow",
            TagColor::Green => "Green",
            TagColor::Teal => "Teal",
            TagColor::Blue => "Blue",
            TagColor::Purple => "Purple",
            TagColor::Pink => "Pink",
            TagColor::Gray => "Gray",
        }
    }

    /// Vibrant yet calm dot hex in dark mode.
    pub fn hex_dark(self) -> &'static str {
        match self {
            TagColor::Red => "#F87171",
            TagColor::Orange => "#FB923C",
            TagColor::Yellow => "#FACC15",
            TagColor::Green => "#4ADE80",
            TagColor::Teal => "#2DD4BF",
            TagColor::Blue => "#60A5FA",
            TagColor::Purple => "#C084FC",
            TagColor::Pink => "#F472B6",
            TagColor::Gray => "#9CA3AF",
        }
    }

    /// Crisp accessible dot hex in light mode.
    pub fn hex_light(self) -> &'static str {
        match self {
            TagColor::Red => "#DC2626",
            TagColor::Orange => "#EA580C",
            TagColor::Yellow => "#CA8A04",
            TagColor::Green => "#16A34A",
            TagColor::Teal => "#0D9488",
            TagColor::Blue => "#2563EB",
            TagColor::Purple => "#9333EA",
            TagColor::Pink => "#DB2777",
            TagColor::Gray => "#64748B",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ClipKind {
    Text {
        chars: usize,
        words: usize,
        lines: usize,
    },
    Code {
        language: String,
        lines: usize,
    },
    Link {
        domain: String,
        path: String,
    },
    Color {
        r: u8,
        g: u8,
        b: u8,
        a: u8,
        hex: String,
        rgb: String,
        hsl: String,
    },
    Image {
        mime: String,
        width: u32,
        height: u32,
        bytes: usize,
        blob_id: String,
    },
    File {
        paths: Vec<String>,
        count: usize,
    },
    Character {
        codepoint: String,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ClipItem {
    pub id: ClipId,
    pub hash: String,
    pub kind: ClipKind,
    pub text: String,
    pub preview: String,
    #[serde(default)]
    pub html: Option<String>,
    pub mime: String,
    #[serde(default)]
    pub source_app: String,
    pub created_at: u64,
    pub used_at: u64,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub pin_updated_at: u64,
    #[serde(default)]
    pub tag: Option<TagColor>,
}

impl Drop for ClipItem {
    fn drop(&mut self) {
        self.text.zeroize();
        self.preview.zeroize();
        if let Some(h) = self.html.as_mut() {
            h.zeroize();
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AnchorSource {
    Caret,
    Pointer,
    Center,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnchorPos {
    pub x: i32,
    pub y: i32,
    pub mon_x: i32,
    pub mon_y: i32,
    pub mon_w: i32,
    pub mon_h: i32,
    /// Height of the text line at a caret anchor; 0 when unknown.
    #[serde(default)]
    pub caret_h: i32,
    /// Left edge and width of the window being typed in (same coordinates
    /// as `x`); width 0 when unknown.
    #[serde(default)]
    pub focus_x: i32,
    #[serde(default)]
    pub focus_w: i32,
    pub source: AnchorSource,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AnchorMode {
    #[default]
    Smart,
    Pointer,
    Center,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum PasteMode {
    #[default]
    Smart,
    Always,
    #[serde(rename = "copy")]
    CopyOnly,
}

impl PasteMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Smart => "smart",
            Self::Always => "always",
            Self::CopyOnly => "copy",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum RetentionMode {
    #[default]
    Age,
    Count,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SyncRole {
    #[default]
    Off,
    Hub,
    Client,
}

pub const DEFAULT_SYNC_PORT: u16 = 47891;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SyncTombstone {
    pub hash: String,
    pub deleted_at_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SyncStatusInfo {
    pub role: SyncRole,
    pub paired: bool,
    pub listen_addr: Option<String>,
    pub hub_addr: String,
    pub last_sync_at: Option<u64>,
    pub last_error: Option<String>,
    pub pinned_count: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct AppSettings {
    pub theme: ThemeMode,
    pub paste_mode: PasteMode,
    pub pin_to_top: bool,
    pub anchor_mode: AnchorMode,
    pub retention_mode: RetentionMode,
    pub max_age_days: u32,
    pub max_items: usize,
    pub max_image_mb: usize,
    pub glass_enabled: bool,
    pub panel_opacity: f64,
    pub paused: bool,
    pub ignored_apps: Vec<String>,
    pub sync_role: SyncRole,
    pub sync_hub_addr: String,
    pub sync_port: u16,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            paste_mode: PasteMode::Smart,
            pin_to_top: false,
            anchor_mode: AnchorMode::Smart,
            retention_mode: RetentionMode::Age,
            max_age_days: 30,
            max_items: 250,
            max_image_mb: 15,
            glass_enabled: true,
            panel_opacity: 0.78,
            paused: false,
            ignored_apps: vec![
                "bitwarden".into(),
                "keepassxc".into(),
                "1password".into(),
                "seahorse".into(),
                "enpass".into(),
                "dashlane".into(),
                "proton-pass".into(),
                "protonpass".into(),
                "vaultwarden".into(),
            ],
            sync_role: SyncRole::Off,
            sync_hub_addr: String::new(),
            sync_port: DEFAULT_SYNC_PORT,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(tag = "filter", content = "tag", rename_all = "lowercase")]
pub enum FilterKind {
    #[default]
    All,
    Pinned,
    Text,
    Images,
    Links,
    Code,
    Files,
    Colors,
    Tag(TagColor),
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct StatusInfo {
    pub version: String,
    pub item_count: usize,
    pub pinned_count: usize,
    pub blob_count: usize,
    pub keyring_status: String,
    pub encrypted: bool,
    pub paused: bool,
}
