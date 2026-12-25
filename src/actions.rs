use crate::protocol::{MediaAction, parse_hotkey, validate_app_target, validate_url};

#[cfg(windows)]
use windows::Win32::{
    System::Shutdown::LockWorkStation,
    UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, SendInput,
        VIRTUAL_KEY, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_VOLUME_DOWN,
        VK_VOLUME_MUTE, VK_VOLUME_UP,
    },
};

#[cfg(windows)]
pub fn virtual_key(action: MediaAction) -> VIRTUAL_KEY {
    match action {
        MediaAction::PlayPause => VK_MEDIA_PLAY_PAUSE,
        MediaAction::PrevTrack => VK_MEDIA_PREV_TRACK,
        MediaAction::NextTrack => VK_MEDIA_NEXT_TRACK,
        MediaAction::VolumeMute => VK_VOLUME_MUTE,
        MediaAction::VolumeDown => VK_VOLUME_DOWN,
        MediaAction::VolumeUp => VK_VOLUME_UP,
    }
}

#[cfg(windows)]
fn key_input(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

#[cfg(windows)]
pub fn execute_command(action: &str, payload: Option<&str>) -> Result<(), String> {
    if let Some(media) = MediaAction::from_str(action) {
        let vk = virtual_key(media);
        let inputs = [
            key_input(vk, KEYBD_EVENT_FLAGS(0)),
            key_input(vk, KEYEVENTF_KEYUP),
        ];
        let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        return if sent == inputs.len() as u32 {
            Ok(())
        } else {
            Err(format!("SendInput sent {sent}/{} events", inputs.len()))
        };
    }

    match action {
        "hotkey" => {
            let combo = payload.ok_or("missing hotkey payload")?;
            let keys = parse_hotkey(combo)?;
            let mut inputs = Vec::with_capacity(keys.len() * 2);
            for &vk in &keys {
                inputs.push(key_input(VIRTUAL_KEY(vk), KEYBD_EVENT_FLAGS(0)));
            }
            for &vk in keys.iter().rev() {
                inputs.push(key_input(VIRTUAL_KEY(vk), KEYEVENTF_KEYUP));
            }
            let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
            if sent != inputs.len() as u32 {
                return Err(format!("SendInput sent {sent}/{} events", inputs.len()));
            }
            Ok(())
        }
        "open_url" => {
            let url = payload.ok_or("missing url payload")?.trim();
            validate_url(url)?;
            std::process::Command::new("rundll32")
                .args(["url.dll,FileProtocolHandler", url])
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("failed to open url: {e}"))
        }
        "launch_app" => {
            let target = payload.ok_or("missing app target")?.trim();
            validate_app_target(target)?;
            let is_uri = target
                .split_once(':')
                .map(|(scheme, _)| {
                    scheme.len() >= 2
                        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '+')
                })
                .unwrap_or(false)
                && !target.contains(' ');
            if is_uri {
                std::process::Command::new("rundll32")
                    .args(["url.dll,FileProtocolHandler", target])
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| format!("failed to launch uri: {e}"))
            } else if target.to_ascii_lowercase().ends_with(".lnk") {
                std::process::Command::new("explorer.exe")
                    .arg(target)
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| format!("failed to open shortcut: {e}"))
            } else {
                std::process::Command::new(target)
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| format!("failed to launch app: {e}"))
            }
        }
        "focus_window" => {
            let raw = payload.ok_or("missing window handle")?.trim();
            let hwnd: u64 = raw.parse().map_err(|_| format!("invalid window handle: {raw}"))?;
            crate::windows_list::focus_window(hwnd)
        }
        "power_lock" => unsafe {
            LockWorkStation().map_err(|e| format!("LockWorkStation failed: {e}"))
        },
        other => Err(format!("unknown action: {other}")),
    }
}

#[cfg(not(windows))]
pub fn execute_command(_action: &str, _payload: Option<&str>) -> Result<(), String> {
    Err("only supported on Windows".into())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn maps_every_action_to_expected_vk() {
        assert_eq!(virtual_key(MediaAction::PlayPause), VK_MEDIA_PLAY_PAUSE);
        assert_eq!(virtual_key(MediaAction::PrevTrack), VK_MEDIA_PREV_TRACK);
        assert_eq!(virtual_key(MediaAction::NextTrack), VK_MEDIA_NEXT_TRACK);
        assert_eq!(virtual_key(MediaAction::VolumeMute), VK_VOLUME_MUTE);
        assert_eq!(virtual_key(MediaAction::VolumeDown), VK_VOLUME_DOWN);
        assert_eq!(virtual_key(MediaAction::VolumeUp), VK_VOLUME_UP);
    }
}
