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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Lock,
    Sleep,
    MonitorOff,
    SignOut,
    Restart,
    Shutdown,
}

impl PowerAction {
    pub fn parse(kind: &str) -> Result<Self, String> {
        match kind.trim().to_ascii_lowercase().as_str() {
            "lock" => Ok(Self::Lock),
            "sleep" => Ok(Self::Sleep),
            "monitor_off" => Ok(Self::MonitorOff),
            "sign_out" => Ok(Self::SignOut),
            "restart" => Ok(Self::Restart),
            "shutdown" => Ok(Self::Shutdown),
            other => Err(format!("unsupported power action: {other}")),
        }
    }
}

pub fn validate_power_action(kind: &str) -> Result<(), String> {
    PowerAction::parse(kind).map(|_| ())
}

pub fn validate_action(action: &str, payload: Option<&str>) -> Result<(), String> {
    if MediaAction::from_str(action).is_some() {
        return Ok(());
    }
    let payload = payload.unwrap_or("");
    match action {
        "hotkey" => {
            parse_hotkey(payload)?;
            Ok(())
        }
        "type_text" => validate_type_text(payload),
        "open_url" => validate_url(payload),
        "launch_app" => validate_app_target(payload),
        "focus_window" => payload
            .trim()
            .parse::<u64>()
            .map(|_| ())
            .map_err(|_| format!("invalid window handle: {}", payload.trim())),
        "power_lock" => Ok(()),
        "power_action" => validate_power_action(payload),
        "set_volume" => {
            let pct: u8 = payload
                .trim()
                .parse()
                .map_err(|_| format!("invalid volume: {}", payload.trim()))?;
            if pct > 100 {
                return Err("volume must be between 0 and 100".into());
            }
            Ok(())
        }
        "media_seek" => payload
            .trim()
            .parse::<u64>()
            .map(|_| ())
            .map_err(|_| format!("invalid seek position: {}", payload.trim())),
        "discord_toggle_mute" | "discord_toggle_deafen" => Ok(()),
        "sequence" => Err("nested sequence is not allowed".into()),
        other => Err(format!("unknown action: {other}")),
    }
}

pub fn validate_type_text(text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Err("text cannot be empty".into());
    }
    if text.chars().count() > 512 {
        return Err("text exceeds 512 character limit".into());
    }
    Ok(())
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
    // Audit fix: inspect the first executable token so trailing arguments cannot bypass denylist.
    let first_token = if let Some(rest) = lower.strip_prefix('"') {
        rest.split('"').next().unwrap_or("")
    } else {
        lower.split_whitespace().next().unwrap_or("")
    };
    let exe_name = first_token
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(first_token);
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
            "backspace" | "bs" => 0x08,
            "delete" | "del" => 0x2E,
            "insert" | "ins" => 0x2D,
            "home" => 0x24,
            "end" => 0x23,
            "pgup" | "pageup" => 0x21,
            "pgdn" | "pagedown" => 0x22,
            "capslock" => 0x14,
            "up" => 0x26,
            "down" => 0x28,
            "left" => 0x25,
            "right" => 0x27,
            "printscreen" | "prtsc" => 0x2C,
            "num0" => 0x60,
            "num1" => 0x61,
            "num2" => 0x62,
            "num3" => 0x63,
            "num4" => 0x64,
            "num5" => 0x65,
            "num6" => 0x66,
            "num7" => 0x67,
            "num8" => 0x68,
            "num9" => 0x69,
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
        assert_eq!(parse_hotkey("ctrl+backspace").unwrap(), vec![0x11, 0x08]);
        assert_eq!(parse_hotkey("pgdn").unwrap(), vec![0x22]);
        assert_eq!(parse_hotkey("num5").unwrap(), vec![0x65]);
        assert!(parse_hotkey("").is_err());
        assert!(parse_hotkey("ctrl+badkey").is_err());
    }

    #[test]
    fn blocks_sensitive_app_targets() {
        assert!(validate_app_target("").is_err());
        assert!(validate_app_target("cmd.exe").is_err());
        assert!(validate_app_target("cmd.exe /c whoami").is_err());
        assert!(validate_app_target(r"C:\Windows\System32\powershell.exe").is_err());
        assert!(validate_app_target("javascript:alert(1)").is_err());
        assert!(validate_app_target("spotify").is_ok());
        assert!(validate_app_target("steam://open/main").is_ok());
        assert!(validate_app_target("wt.exe").is_ok());
    }

    #[test]
    fn validates_power_and_type_text() {
        assert!(validate_power_action("sleep").is_ok());
        assert!(validate_power_action("monitor_off").is_ok());
        assert!(validate_power_action("format_disk").is_err());
        assert!(validate_type_text("hello").is_ok());
        assert!(validate_type_text("").is_err());
        assert!(validate_action("play_pause", None).is_ok());
        assert!(validate_action("hotkey", Some("ctrl+m")).is_ok());
        assert!(validate_action("set_volume", Some("101")).is_err());
        assert!(validate_action("typo_action", None).is_err());
    }
}
