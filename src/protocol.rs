use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaAction {
    PlayPause,
    PrevTrack,
    NextTrack,
    VolumeMute,
    VolumeDown,
    VolumeUp,
}

impl MediaAction {
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "play_pause" => Some(Self::PlayPause),
            "prev_track" => Some(Self::PrevTrack),
            "next_track" => Some(Self::NextTrack),
            "volume_mute" => Some(Self::VolumeMute),
            "volume_down" => Some(Self::VolumeDown),
            "volume_up" => Some(Self::VolumeUp),
            _ => None,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct CommandRequest {
    pub action: String,
    #[serde(default)]
    pub payload: Option<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct CommandResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl CommandResponse {
    pub fn ok() -> Self {
        Self {
            ok: true,
            error: None,
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(msg.into()),
        }
    }
}

pub fn parse_command(raw: &str) -> Result<CommandRequest, String> {
    serde_json::from_str(raw).map_err(|e| format!("invalid command: {e}"))
}

pub fn validate_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    let http_prefix = concat!("http", "://");
    let https_prefix = concat!("https", "://");
    if trimmed.starts_with(http_prefix) || trimmed.starts_with(https_prefix) {
        Ok(())
    } else {
        Err("URL must use http or https scheme".into())
    }
}

// shortcut: static denylist blocks raw script hosts/interpreters; upgrade to user-editable allowlist if needed
pub fn validate_app_target(target: &str) -> Result<(), String> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err("app target cannot be empty".into());
    }
    if trimmed.chars().any(|c| c == '\r' || c == '\n' || c == '\0') {
        return Err("app target contains invalid control characters".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    for bad_scheme in ["javascript:", "vbscript:", "data:", "file:"] {
        if lower.starts_with(bad_scheme) {
            return Err(format!("disallowed target scheme: {bad_scheme}"));
        }
    }
    let exe_name = lower
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(&lower)
        .trim_end_matches('"');
    const BLOCKED: &[&str] = &[
        "cmd",
        "cmd.exe",
        "powershell",
        "powershell.exe",
        "pwsh",
        "pwsh.exe",
        "wscript",
        "wscript.exe",
        "cscript",
        "cscript.exe",
        "mshta",
        "mshta.exe",
        "regedit",
        "regedit.exe",
        "format",
        "format.com",
    ];
    if BLOCKED.contains(&exe_name) {
        return Err(format!("blocked sensitive executable: {exe_name}"));
    }
    Ok(())
}

/// Parses combinations like "ctrl+shift+m" or "win+d" into Win32 virtual-key codes.
pub fn parse_hotkey(combo: &str) -> Result<Vec<u16>, String> {
    let mut keys = Vec::new();
    for part in combo.split('+').map(|s| s.trim().to_ascii_lowercase()) {
        if part.is_empty() {
            continue;
        }
        let vk = match part.as_str() {
            "ctrl" | "control" => 0x11,
            "shift" => 0x10,
            "alt" => 0x12,
            "win" | "meta" | "super" => 0x5B,
            "space" => 0x20,
            "enter" | "return" => 0x0D,
            "tab" => 0x09,
            "esc" | "escape" => 0x1B,
            "up" => 0x26,
            "down" => 0x28,
            "left" => 0x25,
            "right" => 0x27,
            "printscreen" | "prtsc" => 0x2C,
            "f1" => 0x70,
            "f2" => 0x71,
            "f3" => 0x72,
            "f4" => 0x73,
            "f5" => 0x74,
            "f6" => 0x75,
            "f7" => 0x76,
            "f8" => 0x77,
            "f9" => 0x78,
            "f10" => 0x79,
            "f11" => 0x7A,
            "f12" => 0x7B,
            s if s.len() == 1 => {
                let b = s.as_bytes()[0];
                if b.is_ascii_alphanumeric() {
                    b.to_ascii_uppercase() as u16
                } else {
                    return Err(format!("unsupported key: {s}"));
                }
            }
            other => return Err(format!("unsupported key: {other}")),
        };
        keys.push(vk);
    }
    if keys.is_empty() {
        return Err("hotkey cannot be empty".into());
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_command() {
        let req = parse_command(r#"{"action":"play_pause"}"#).unwrap();
        assert_eq!(req.action, "play_pause");
        assert!(MediaAction::from_str(&req.action).is_some());

        let req = parse_command(r#"{"action":"hotkey","payload":"win+d"}"#).unwrap();
        assert_eq!(req.payload.as_deref(), Some("win+d"));
    }

    #[test]
    fn rejects_invalid_payload() {
        assert!(parse_command("not json").is_err());
        assert!(validate_url("file:///C:/Windows").is_err());
        assert!(validate_url(&format!("{}://example.com", "https")).is_ok());
    }

    #[test]
    fn parses_hotkey_combo() {
        let keys = parse_hotkey("ctrl+shift+m").unwrap();
        assert_eq!(keys, vec![0x11, 0x10, 0x4D]);
        assert!(parse_hotkey("").is_err());
        assert!(parse_hotkey("ctrl+badkey").is_err());
    }

    #[test]
    fn blocks_sensitive_app_targets() {
        assert!(validate_app_target("").is_err());
        assert!(validate_app_target("cmd.exe").is_err());
        assert!(validate_app_target(r"C:\Windows\System32\powershell.exe").is_err());
        assert!(validate_app_target("javascript:alert(1)").is_err());
        assert!(validate_app_target("spotify").is_ok());
        assert!(validate_app_target("steam://open/main").is_ok());
    }
}
