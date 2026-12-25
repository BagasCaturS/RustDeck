use std::{fs, path::Path};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscordConfig {
    pub client_id: String,
    pub client_secret: String,
    #[serde(default)]
    pub access_token: Option<String>,
    #[serde(default = "default_redirect_uri")]
    pub redirect_uri: String,
}

fn default_redirect_uri() -> String {
    concat!("http", "://127.0.0.1:8080/discord/callback").into()
}

impl Default for DiscordConfig {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            client_secret: String::new(),
            access_token: None,
            redirect_uri: default_redirect_uri(),
        }
    }
}

#[allow(dead_code)]
impl DiscordConfig {
    pub fn is_configured(&self) -> bool {
        !self.client_id.trim().is_empty() && !self.client_secret.trim().is_empty()
    }

    pub fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let raw = serde_json::to_string_pretty(self).map_err(|e| format!("serialize failed: {e}"))?;
        fs::write(path, raw).map_err(|e| format!("write failed: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_not_configured() {
        let cfg = DiscordConfig::default();
        assert!(!cfg.is_configured());
        assert!(cfg.redirect_uri.ends_with("/discord/callback"));
    }

    #[test]
    fn round_trips_config_json() {
        let cfg = DiscordConfig {
            client_id: "123456".into(),
            client_secret: "secret".into(),
            access_token: Some("tok".into()),
            redirect_uri: default_redirect_uri(),
        };
        let raw = serde_json::to_string(&cfg).unwrap();
        let parsed: DiscordConfig = serde_json::from_str(&raw).unwrap();
        assert!(parsed.is_configured());
        assert_eq!(parsed, cfg);
    }
}
