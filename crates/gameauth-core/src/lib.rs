pub mod backup;
pub mod compat;
pub mod diag;
pub mod metrics;
pub mod process;
pub mod vault;

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, GameAuthError>;

#[derive(Debug)]
pub enum GameAuthError {
    Io(std::io::Error),
    Json(serde_json::Error),
    TomlDe(toml::de::Error),
    TomlSer(toml::ser::Error),
    Win32 { op: &'static str, code: u32 },
    ProtectedProcess(String),
    NotFound(String),
    Config(String),
    Auth(String),
    InvalidInput(String),
}

impl fmt::Display for GameAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io error: {e}"),
            Self::Json(e) => write!(f, "json error: {e}"),
            Self::TomlDe(e) => write!(f, "toml parse error: {e}"),
            Self::TomlSer(e) => write!(f, "toml encode error: {e}"),
            Self::Win32 { op, code } => write!(f, "win32 error in {op}: 0x{code:08x}"),
            Self::ProtectedProcess(name) => write!(f, "refusing to touch protected process: {name}"),
            Self::NotFound(what) => write!(f, "not found: {what}"),
            Self::Config(msg) => write!(f, "config error: {msg}"),
            Self::Auth(msg) => write!(f, "auth error: {msg}"),
            Self::InvalidInput(msg) => write!(f, "invalid input: {msg}"),
        }
    }
}

impl std::error::Error for GameAuthError {}

impl From<std::io::Error> for GameAuthError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<serde_json::Error> for GameAuthError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

impl From<toml::de::Error> for GameAuthError {
    fn from(e: toml::de::Error) -> Self {
        Self::TomlDe(e)
    }
}

impl From<toml::ser::Error> for GameAuthError {
    fn from(e: toml::ser::Error) -> Self {
        Self::TomlSer(e)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Steam,
    Ubisoft,
    Epic,
    BattleNet,
    Ea,
}

impl Platform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Steam => "steam",
            Self::Ubisoft => "ubisoft",
            Self::Epic => "epic",
            Self::BattleNet => "battlenet",
            Self::Ea => "ea",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Steam => "Steam",
            Self::Ubisoft => "Ubisoft Connect",
            Self::Epic => "Epic Games",
            Self::BattleNet => "Battle.net",
            Self::Ea => "EA App",
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

/// Ordered by engineering preference: A > B > C > D.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Strategy {
    /// Original official backend/services without frontend UI.
    A,
    /// Independent native authentication/launch adapter using supported flows.
    B,
    /// Temporary bootstrap of original client with controlled UI/CEF reduction.
    C,
    /// Compatible fallback to original unmodified launcher behavior.
    D,
}

impl Strategy {
    pub fn label(self) -> &'static str {
        match self {
            Self::A => "A (Official Backend)",
            Self::B => "B (Independent Auth)",
            Self::C => "C (Temp Bootstrap)",
            Self::D => "D (Native Fallback)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LaunchMode {
    Auto,
    Minimal,
    PruneCef,
    Fallback,
}

impl LaunchMode {
    pub fn parse(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "minimal" | "settings-minimal" => Ok(Self::Minimal),
            "prune-cef" | "prune" => Ok(Self::PruneCef),
            "fallback" | "native" => Ok(Self::Fallback),
            other => Err(GameAuthError::InvalidInput(format!(
                "unknown launch mode '{other}' (expected: auto, minimal, prune-cef, fallback)"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessRole {
    GameAuthRuntime,
    Game,
    AntiCheat,
    SteamHost,
    CoreBackend,
    FrontendCef,
    FrontendWebView,
    Overlay,
    CrashReporter,
    UpdateOnly,
    Unknown,
}

impl ProcessRole {
    pub fn label(self) -> &'static str {
        match self {
            Self::GameAuthRuntime => "GameAuth Runtime",
            Self::Game => "Game",
            Self::AntiCheat => "Anti-Cheat (Protected)",
            Self::SteamHost => "Steam Host",
            Self::CoreBackend => "Core Backend",
            Self::FrontendCef => "Frontend CEF",
            Self::FrontendWebView => "Frontend WebView2",
            Self::Overlay => "Overlay",
            Self::CrashReporter => "Crash Reporter",
            Self::UpdateOnly => "Update/Maintenance",
            Self::Unknown => "Other",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedGame {
    pub id: String,
    pub name: String,
    pub primary_platform: Platform,
    pub secondary_platform: Option<Platform>,
    pub steam_appid: Option<String>,
    pub provider_app_id: Option<String>,
    pub install_dir: PathBuf,
    pub anti_cheats: Vec<String>,
    pub is_priority: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallInfo {
    pub platform: Platform,
    pub installed: bool,
    pub version: Option<String>,
    pub root_dir: Option<PathBuf>,
    pub main_exe: Option<PathBuf>,
    pub backend_exe: Option<PathBuf>,
    pub tech_stack: String,
    pub uri_registered: bool,
    pub uri_command: Option<String>,
    pub notes: Vec<String>,
}

/// Returns `%LOCALAPPDATA%\GameAuth` (falling back to current dir if unset).
pub fn data_dir() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        PathBuf::from(local).join("GameAuth")
    } else {
        PathBuf::from(".gameauth")
    }
}

pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}

pub fn vault_dir() -> PathBuf {
    data_dir().join("vault")
}

pub fn config_path() -> PathBuf {
    data_dir().join("compatibility.toml")
}

pub fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
