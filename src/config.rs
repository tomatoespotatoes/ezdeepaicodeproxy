//! Configuration: file + environment, validated before anything starts.
//!
//! Every build- or lane-dependent number lives here and nowhere else, so a
//! changed lane is one file edit rather than a hunt through modules. Each
//! default below records where it came from; a value nobody measured says so.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// Where the honest prompt ceiling comes from.
///
/// Measured on api.deepai.org with head/mid/tail canaries: the lane delivered
/// a 43,516-token prompt whole and decapitated 43,813, keeping the tail and
/// dropping the front (system message included) while still answering 200, so
/// the knee sits between those two. 40,000 leaves ~3.5k of margin under the
/// worst observed knee. The catalog still advertises 320,000 for most ids.
///
/// Re-probed 2026-12 on the current lane (this fork): head/middle/tail
/// canaries all recalled at ~40k input tokens; by ~80–150k the lane keeps
/// head + tail and compacts the middle away (reporting ~1.5k prompt tokens,
/// i.e. its compacted representation), on every free model including the
/// 1M-claimed muse-ember. The knee has not moved enough to raise the cap.
pub const MEASURED_PROMPT_KNEE: u32 = 43_516;

pub const DEFAULT_CONTEXT_CAP: u32 = 40_000;
/// Catalog advertises up to 131,072. 8,192 keeps prompt + answer inside the
/// same 43.5k wall with room for the trim note. Also a hard lane limit,
/// re-measured: requesting 32,768 output tokens on the live lane returned
/// exactly 8,192 completion tokens with finish=length.
pub const DEFAULT_OUTPUT_CAP: u32 = 8_192;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub server: ServerConfig,
    pub lane: LaneConfig,
    pub guard: GuardConfig,
    pub store: StoreConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    /// Open the control room in the default browser on start.
    pub open_browser: bool,
    /// When set, clients must present this token. `None` means local-only,
    /// which is a different thing from an empty token and is kept distinct.
    pub gateway_token: Option<String>,
    pub extra_tokens: Vec<String>,
    /// Directory holding the control-room assets. Missing is not fatal: the
    /// gateway still serves the API and reports the UI as absent.
    pub static_dir: PathBuf,
    /// Allow the admin API from loopback without a token.
    pub trust_loopback: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LaneConfig {
    pub origin: String,
    /// Sent as X-DeepAI-Code-Theos. `4` is accepted by the live lane as of the
    /// last probe; anything missing or unknown answers 426 lane_version_unsupported.
    pub lane_version: String,
    pub user_agent: String,
    pub models_path: String,
    pub chat_path: String,
    pub theos_path: String,
    pub connect_timeout_secs: u64,
    pub request_timeout_secs: u64,
    /// The catalog is polled by every client, so one copy is shared.
    pub catalog_ttl_secs: u64,
    /// Host fingerprint the lane expects. `None` derives it from the machine.
    pub machine_id: Option<String>,
    /// `None` = expose every 0-Theos model detected from the live cards.
    /// `Some(list)` = expose exactly these ids, intersected with the free
    /// set: pinning a paid id never makes it usable in this fork.
    pub pinned_models: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Estimator {
    /// cl100k_base BPE. Measured on this machine: 63 chars of prose = 13
    /// tokens, 54 chars of Rust = 25 tokens, i.e. 4.8 and 2.2 chars/token.
    Bpe,
    /// No-vocabulary fallback: weighted byte classes. Roughly the same shape
    /// as BPE without the 10 MB table.
    Heuristic,
}

impl Default for Estimator {
    fn default() -> Self {
        Estimator::Bpe
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GuardConfig {
    /// Advertised and enforced prompt ceiling. 0 disables the guard entirely.
    pub context_cap: u32,
    /// Advertised and enforced completion ceiling. 0 disables.
    pub output_cap: u32,
    /// Messages retained per conversation.
    pub memory_turns: u32,
    /// Conversations retained.
    pub memory_sessions: u32,
    pub estimator: Estimator,
    /// Fold the provider's reported prompt_tokens back into the estimator.
    pub calibrate: bool,
    /// Messages per conversation beyond which the oldest are dropped.
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StoreConfig {
    pub path: PathBuf,
    /// Request log rows retained; the control room shows the newest first.
    pub request_retention: u32,
}

/// Port this fork listens on. The service install binds exactly this.
pub const DEFAULT_PORT: u16 = 6967;

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: DEFAULT_PORT,
            open_browser: true,
            gateway_token: None,
            extra_tokens: Vec::new(),
            static_dir: PathBuf::from("ui/dist"),
            trust_loopback: true,
        }
    }
}

impl Default for LaneConfig {
    fn default() -> Self {
        Self {
            origin: "https://api.deepai.org".into(),
            lane_version: "4".into(),
            user_agent: "DeepAI-Code".into(),
            models_path: "/deepai_code/models".into(),
            chat_path: "/deepai_code/chat/completions".into(),
            theos_path: "/deepai_code/theos".into(),
            connect_timeout_secs: 15,
            request_timeout_secs: 300,
            catalog_ttl_secs: 600,
            machine_id: None,
            pinned_models: None,
        }
    }
}

impl Default for GuardConfig {
    fn default() -> Self {
        Self {
            context_cap: DEFAULT_CONTEXT_CAP,
            output_cap: DEFAULT_OUTPUT_CAP,
            memory_turns: 600,
            memory_sessions: 64,
            estimator: Estimator::Bpe,
            calibrate: true,
            note: "[earlier turns trimmed to fit the model's usable context]".into(),
        }
    }
}

impl Default for StoreConfig {
    fn default() -> Self {
        Self {
            path: PathBuf::from("data/deeplane.sqlite3"),
            request_retention: 5_000,
        }
    }
}

/// One environment override that actually applied, for the startup report.
#[derive(Debug, Clone, Serialize)]
pub struct EnvOverride {
    pub name: String,
    pub value: String,
}

impl Config {
    /// Load the first config file that exists, then apply environment overrides.
    pub fn load(explicit: Option<&Path>) -> Result<(Self, Option<PathBuf>, Vec<EnvOverride>)> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(path) = explicit {
            candidates.push(path.to_path_buf());
        }
        candidates.push(PathBuf::from("deeplane.toml"));
        // Portable/service layout: the exe ships next to its config, but a
        // Windows service starts with C:\Windows\System32 as its directory,
        // so the working directory alone can never be trusted to find it.
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let beside_exe = dir.join("deeplane.toml");
                if !candidates.contains(&beside_exe) {
                    candidates.push(beside_exe);
                }
            }
        }

        let mut chosen = None;
        let mut cfg = Config::default();
        for path in &candidates {
            if path.is_file() {
                let text = std::fs::read_to_string(path)?;
                cfg = toml::from_str(&text)
                    .map_err(|e| Error::Config(format!("{}: {e}", path.display())))?;
                chosen = Some(path.clone());
                break;
            }
        }
        if let Some(path) = explicit {
            if chosen.is_none() {
                return Err(Error::Config(format!(
                    "--config {} does not exist",
                    path.display()
                )));
            }
        }

        let applied = cfg.apply_env();
        cfg.validate()?;
        Ok((cfg, chosen, applied))
    }

    /// Environment beats the file, which beats the defaults.
    ///
    /// The DEEPAI_* names are the old Python proxy's, accepted so an existing
    /// shell setup keeps working; DEEPLANE_* wins when both are present.
    fn apply_env(&mut self) -> Vec<EnvOverride> {
        let mut applied = Vec::new();
        let get = |applied: &mut Vec<EnvOverride>, name: &str| -> Option<String> {
            let value = std::env::var(name).ok()?;
            let trimmed = value.trim().to_string();
            if trimmed.is_empty() {
                return None;
            }
            applied.push(EnvOverride {
                name: name.to_string(),
                value: redact(&trimmed),
            });
            Some(trimmed)
        };

        for pair in [
            ("DEEPLANE_HOST", "DEEPAI_HOST"),
            ("DEEPLANE_PORT", "DEEPAI_PORT"),
        ] {
            for name in [pair.0, pair.1] {
                if let Some(v) = get(&mut applied, name) {
                    match name {
                        n if n.contains("HOST") => self.server.host = v,
                        _ => match v.parse::<u16>() {
                            Ok(p) => self.server.port = p,
                            Err(_) => {
                                self.server.port = DEFAULT_PORT;
                            }
                        },
                    }
                    break;
                }
            }
        }

        for name in ["DEEPLANE_GATEWAY_TOKEN", "DEEPAI_GATEWAY_TOKEN"] {
            if let Some(v) = get(&mut applied, name) {
                self.server.gateway_token = Some(v);
                break;
            }
        }
        for name in ["DEEPLANE_EXTRA_TOKENS", "DEEPAI_EXTRA_TOKENS"] {
            if let Some(v) = get(&mut applied, name) {
                self.server
                    .extra_tokens
                    .extend(v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()));
                break;
            }
        }
        for name in ["DEEPLANE_CONTEXT_CAP", "DEEPAI_CONTEXT_CAP"] {
            if let Some(v) = get(&mut applied, name) {
                if let Ok(n) = v.parse::<u32>() {
                    self.guard.context_cap = n;
                }
                break;
            }
        }
        for name in ["DEEPLANE_OUTPUT_CAP", "DEEPAI_OUTPUT_CAP"] {
            if let Some(v) = get(&mut applied, name) {
                if let Ok(n) = v.parse::<u32>() {
                    self.guard.output_cap = n;
                }
                break;
            }
        }
        for name in ["DEEPLANE_MEMORY_TURNS", "DEEPAI_MEMORY_TURNS"] {
            if let Some(v) = get(&mut applied, name) {
                if let Ok(n) = v.parse::<u32>() {
                    self.guard.memory_turns = n;
                }
                break;
            }
        }
        for name in ["DEEPLANE_MEMORY_SESSIONS", "DEEPAI_MEMORY_SESSIONS"] {
            if let Some(v) = get(&mut applied, name) {
                if let Ok(n) = v.parse::<u32>() {
                    self.guard.memory_sessions = n;
                }
                break;
            }
        }
        for name in ["DEEPLANE_MACHINE", "DEEPAI_MACHINE"] {
            if let Some(v) = get(&mut applied, name) {
                self.lane.machine_id = Some(v.to_lowercase());
                break;
            }
        }
        for name in ["DEEPLANE_LANE_ORIGIN"] {
            if let Some(v) = get(&mut applied, name) {
                self.lane.origin = v.trim_end_matches('/').to_string();
                break;
            }
        }
        for name in ["DEEPLANE_LANE_VERSION"] {
            if let Some(v) = get(&mut applied, name) {
                self.lane.lane_version = v;
                break;
            }
        }
        for name in ["DEEPLANE_DATA_DIR"] {
            if let Some(v) = get(&mut applied, name) {
                self.store.path = PathBuf::from(&v).join("deeplane.sqlite3");
                break;
            }
        }
        for name in ["DEEPLANE_STATIC_DIR"] {
            if let Some(v) = get(&mut applied, name) {
                self.server.static_dir = PathBuf::from(v);
                break;
            }
        }
        applied
    }

    fn validate(&mut self) -> Result<()> {
        if self.server.host.trim().is_empty() {
            return Err(Error::Config("server.host is empty".into()));
        }
        if self.server.port == 0 {
            return Err(Error::Config("server.port must be non-zero".into()));
        }
        if self.guard.context_cap != 0 && self.guard.context_cap < 2_048 {
            return Err(Error::Config(format!(
                "guard.context_cap {} is below the 2048 minimum (use 0 to disable the guard)",
                self.guard.context_cap
            )));
        }
        if self.guard.output_cap != 0 && self.guard.output_cap < 256 {
            return Err(Error::Config(format!(
                "guard.output_cap {} is below the 256 minimum (use 0 to disable)",
                self.guard.output_cap
            )));
        }
        if self.guard.memory_turns < 8 {
            return Err(Error::Config(format!(
                "guard.memory_turns {} would starve tool loops; minimum is 8",
                self.guard.memory_turns
            )));
        }
        if self.lane.lane_version.trim().is_empty() {
            return Err(Error::Config(
                "lane.lane_version is empty; the lane answers 426 without it".into(),
            ));
        }
        self.server.host = self.server.host.trim().to_string();
        self.lane.origin = self.lane.origin.trim_end_matches('/').to_string();
        Ok(())
    }

    /// Absolute path of the SQLite store, created on demand.
    pub fn store_path(&self) -> PathBuf {
        resolve_relative(&self.store.path)
    }

    pub fn static_dir(&self) -> PathBuf {
        resolve_relative(&self.server.static_dir)
    }

    pub fn base_url(&self) -> String {
        format!("http://{}:{}", self.server.host, self.server.port)
    }

    /// Effective machine fingerprint, computed once and reused.
    pub fn machine(&self) -> Option<String> {
        if let Some(m) = &self.lane.machine_id {
            return Some(m.clone());
        }
        machine_id()
    }
}

/// sha256 of the SMBIOS UUID, falling back to the registry MachineGuid.
///
/// The lane fingerprints the host; without this /theos answers 403
/// machine_required, which looks like a dead key but is a missing header.
fn machine_id() -> Option<String> {
    let uuid = command_stdout(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-CimInstance Win32_ComputerSystemProduct).UUID",
        ],
    );
    if let Some(raw) = uuid {
        let value = raw.trim().to_lowercase();
        let placeholder = matches!(
            value.as_str(),
            "" | "00000000-0000-0000-0000-000000000000"
                | "ffffffff-ffff-ffff-ffff-ffffffffffff"
                | "03000200-0400-0500-0006-000700080009"
        );
        if !placeholder {
            return Some(sha256_hex(&value));
        }
    }
    let guid = command_stdout(
        "reg",
        &[
            "query",
            r"HKLM\SOFTWARE\Microsoft\Cryptography",
            "/v",
            "MachineGuid",
        ],
    )?;
    for line in guid.lines() {
        if line.contains("MachineGuid") {
            if let Some(last) = line.split_whitespace().last() {
                let value = last.trim().to_lowercase();
                if !value.is_empty() {
                    return Some(sha256_hex(&value));
                }
            }
        }
    }
    None
}

/// Resolve a relative path against the working directory during development
/// (where `deeplane.toml` / `data/` live together), and against the exe
/// directory for the shipped service layout (where the service's working
/// directory is System32 and would silently scatter state there).
fn resolve_relative(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cwd.join("deeplane.toml").is_file() {
        return cwd.join(path);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("deeplane.toml").is_file() {
                return dir.join(path);
            }
        }
    }
    cwd.join(path)
}

fn command_stdout(program: &str, args: &[&str]) -> Option<String> {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn sha256_hex(value: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    hex::encode(hasher.finalize())
}

/// Values that look like credentials are never echoed back verbatim.
pub fn redact(value: &str) -> String {
    let n = value.chars().count();
    if n <= 8 {
        return "*".repeat(n.max(1));
    }
    let head: String = value.chars().take(4).collect();
    let tail: String = value.chars().skip(n - 2).collect();
    format!("{head}...{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_measured_ones() {
        let cfg = Config::default();
        assert_eq!(cfg.guard.context_cap, 40_000);
        assert_eq!(cfg.guard.output_cap, 8_192);
        assert!(cfg.guard.context_cap < MEASURED_PROMPT_KNEE);
        assert_eq!(cfg.lane.lane_version, "4");
        assert_eq!(cfg.server.port, DEFAULT_PORT);
        assert_eq!(cfg.server.port, 6967);
        assert!(cfg.server.gateway_token.is_none());
    }

    #[test]
    fn validation_rejects_a_cap_that_cannot_work() {
        let mut cfg = Config::default();
        cfg.guard.context_cap = 512;
        assert!(cfg.validate().is_err());
        // 0 is the documented way to disable, not a bad number
        cfg.guard.context_cap = 0;
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn redaction_keeps_a_hint_and_loses_the_secret() {
        let masked = redact("abcd1234567890wxyz");
        assert!(masked.starts_with("abcd"));
        assert!(masked.ends_with("yz"));
        assert!(!masked.contains("1234567890"));
    }
}
