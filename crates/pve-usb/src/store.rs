//! Saved servers, device groups and settings, in one JSON file. Passwords and
//! token secrets are not in this file: see `secrets`.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AuthKind {
    Token,
    Password,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub url: String,
    pub auth: AuthKind,
    /// `name@realm`.
    pub user: String,
    #[serde(default)]
    pub token_id: Option<String>,
    /// Trusted certificate fingerprint (SHA-256), for a self-signed server.
    #[serde(default)]
    pub fingerprint: Option<String>,
    /// Keep the password or token secret in the system keychain.
    #[serde(default)]
    pub remember: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GroupItem {
    /// A `usbN` value, such as `mapping=keyboard` or `host=046d:c52b`.
    pub spec: String,
    /// The node, for host and port specs.
    #[serde(default)]
    pub node: Option<String>,
    pub label: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    /// Groups belong to one server, because device ids are local to it.
    pub profile_id: String,
    pub name: String,
    pub items: Vec<GroupItem>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Seconds between automatic refreshes. 0 turns them off.
    #[serde(default = "default_refresh")]
    pub refresh_secs: u32,
    #[serde(default)]
    pub last_profile: Option<String>,
}

fn default_refresh() -> u32 {
    15
}

impl Default for Settings {
    fn default() -> Self {
        Self { refresh_secs: default_refresh(), last_profile: None }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default)]
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub settings: Settings,
}

pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the file. A missing file gives an empty config. A damaged file is
    /// kept as `.bak` and an empty config is returned, so the app still starts.
    pub fn load(&self) -> Config {
        let Ok(text) = fs::read_to_string(&self.path) else { return Config::default() };
        match serde_json::from_str(&text) {
            Ok(c) => c,
            Err(_) => {
                let _ = fs::copy(&self.path, self.path.with_extension("json.bak"));
                Config::default()
            }
        }
    }

    /// Writes to a temporary file, then renames it over the old one.
    pub fn save(&self, config: &Config) -> Result<()> {
        let err = |e: std::io::Error| Error::Storage(format!("Could not save settings to {}: {e}", self.path.display()));
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(err)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(config).map_err(|e| Error::Storage(e.to_string()))?;
        fs::write(&tmp, text).map_err(err)?;
        fs::rename(&tmp, &self.path).map_err(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let dir = std::env::temp_dir().join(format!("pve-usb-store-{}", std::process::id()));
        let store = Store::new(dir.join("config.json"));
        assert!(store.load().profiles.is_empty());
        let mut c = Config::default();
        c.profiles.push(Profile {
            id: "p1".into(),
            name: "Lab".into(),
            url: "pve.lan".into(),
            auth: AuthKind::Token,
            user: "root@pam".into(),
            token_id: Some("vum".into()),
            fingerprint: None,
            remember: true,
        });
        c.groups.push(Group {
            id: "g1".into(),
            profile_id: "p1".into(),
            name: "Desk".into(),
            items: vec![GroupItem { spec: "mapping=kb".into(), node: None, label: "kb".into() }],
        });
        store.save(&c).unwrap();
        let back = store.load();
        assert_eq!(back.profiles[0].token_id.as_deref(), Some("vum"));
        assert_eq!(back.groups[0].items[0].spec, "mapping=kb");
        assert_eq!(back.settings.refresh_secs, 15);

        fs::write(store.path(), "{not json").unwrap();
        assert!(store.load().profiles.is_empty());
        assert!(dir.join("config.json.bak").exists());
        let _ = fs::remove_dir_all(dir);
    }
}
