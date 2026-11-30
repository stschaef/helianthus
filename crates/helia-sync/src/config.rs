//! Configuration: the server's, its device list, and a client's.
//!
//! Nothing here lives in the synced tree: configuration and tokens are per
//! machine, under `~/.config/helia/`.

use std::collections::BTreeMap;
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};

pub fn expand(p: &str) -> Utf8PathBuf {
    if let Some(rest) = p.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
    {
        return Utf8PathBuf::from(home).join(rest);
    }
    Utf8PathBuf::from(p)
}

pub fn config_dir() -> Utf8PathBuf {
    expand("~/.config/helia")
}

/// `~/.config/helia/sync-server.toml`.
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct ServerConfig {
    /// The synced tree (a git working copy: history is written there).
    pub root: String,
    /// Loopback only: `tailscale serve` puts it on the tailnet with HTTPS.
    #[serde(default = "default_listen")]
    pub listen: String,
    /// Tailscale logins allowed in (the `Tailscale-User-Login` header that
    /// `tailscale serve` sets). Empty: no header is required, for tests on
    /// one machine only.
    #[serde(default)]
    pub allow_logins: Vec<String>,
    /// The origin the web app is served from, for the browser's `Origin`
    /// check (`https://hub.example.ts.net:8891`).
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default = "default_devices")]
    pub devices: String,
    /// Seconds without edits before history is committed.
    #[serde(default = "default_quiet")]
    pub quiet_secs: u64,
    /// Push after each history commit.
    #[serde(default)]
    pub push: bool,
    /// What `helia deploy NAME` runs, in the root: `public = ["tools/deploy.sh"]`.
    /// `--dry-run` is appended for a dry run.
    #[serde(default)]
    pub deploy: BTreeMap<String, Vec<String>>,
    /// The private site, for the web app's preview links.
    #[serde(default)]
    pub site: Option<String>,
}

fn default_listen() -> String {
    "127.0.0.1:8891".into()
}
fn default_devices() -> String {
    "~/.config/helia/sync-devices.toml".into()
}
fn default_quiet() -> u64 {
    300
}

impl ServerConfig {
    pub fn load(path: &Utf8Path) -> io::Result<ServerConfig> {
        let text = std::fs::read_to_string(path).map_err(|e| io::Error::new(e.kind(), format!("{path}: {e}")))?;
        let c: ServerConfig = toml::from_str(&text).map_err(|e| io::Error::other(format!("{path}: {e}")))?;
        let host = c.listen.rsplit_once(':').map(|(h, _)| h).unwrap_or("");
        if !(host.starts_with("127.") || host == "[::1]" || host == "localhost") {
            return Err(io::Error::other(format!(
                "{path}: listen = \"{}\" is not a loopback address; the server is reached through `tailscale serve`",
                c.listen
            )));
        }
        Ok(c)
    }
}

/// `~/.config/helia/sync-devices.toml`: each device's token, hashed.
#[derive(Serialize, Deserialize, Default, Debug)]
pub struct Devices {
    #[serde(default)]
    pub devices: BTreeMap<String, Device>,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "kebab-case")]
pub struct Device {
    pub token_hash: String,
    #[serde(default)]
    pub added: String,
}

impl Devices {
    pub fn load(path: &Utf8Path) -> Devices {
        std::fs::read_to_string(path).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Utf8Path) -> io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let text = toml::to_string(self).map_err(io::Error::other)?;
        write_private(path, text.as_bytes())
    }

    /// The device a token belongs to.
    pub fn check(&self, token: &str) -> Option<String> {
        let h = blake3::hash(token.as_bytes()).to_hex().to_string();
        self.devices.iter().find(|(_, d)| constant_eq(d.token_hash.as_bytes(), h.as_bytes())).map(|(n, _)| n.clone())
    }

    /// Add `name` with a fresh token, returned once.
    pub fn add(&mut self, name: &str, added: &str) -> String {
        let mut b = [0u8; 32];
        getrandom::fill(&mut b).expect("system randomness");
        let token: String = b.iter().map(|x| format!("{x:02x}")).collect();
        let token_hash = blake3::hash(token.as_bytes()).to_hex().to_string();
        self.devices.insert(name.to_string(), Device { token_hash, added: added.to_string() });
        token
    }
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Write a file only its owner can read.
pub fn write_private(path: &Utf8Path, bytes: &[u8]) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    std::io::Write::write_all(&mut f, bytes)?;
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600))
}

/// `~/.config/helia/sync.toml` on a device.
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct ClientConfig {
    /// `wss://hub.example.ts.net:8891/sync`
    pub server: String,
    pub device: String,
    #[serde(default = "default_token_file")]
    pub token_file: String,
    pub root: String,
}

fn default_token_file() -> String {
    "~/.config/helia/sync-token".into()
}

impl ClientConfig {
    pub fn load(path: &Utf8Path) -> io::Result<ClientConfig> {
        let text = std::fs::read_to_string(path).map_err(|e| io::Error::new(e.kind(), format!("{path}: {e}")))?;
        toml::from_str(&text).map_err(|e| io::Error::other(format!("{path}: {e}")))
    }

    pub fn token(&self) -> io::Result<String> {
        let p = expand(&self.token_file);
        Ok(std::fs::read_to_string(&p).map_err(|e| io::Error::new(e.kind(), format!("{p}: {e}")))?.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_check_by_hash() {
        let mut d = Devices::default();
        let t = d.add("laptop", "2026-11-12");
        assert_eq!(d.check(&t).as_deref(), Some("laptop"));
        assert_eq!(d.check("nope"), None);
        assert!(!toml::to_string(&d).unwrap().contains(&t));
    }

    #[test]
    fn server_listens_on_loopback_only() {
        let d = tempfile::tempdir().unwrap();
        let p = Utf8PathBuf::from_path_buf(d.path().join("s.toml")).unwrap();
        std::fs::write(&p, "root = \"/x\"\nlisten = \"0.0.0.0:8891\"\n").unwrap();
        assert!(ServerConfig::load(&p).is_err());
        std::fs::write(&p, "root = \"/x\"\n").unwrap();
        assert_eq!(ServerConfig::load(&p).unwrap().listen, "127.0.0.1:8891");
    }
}
