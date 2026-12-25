use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{RwLock, broadcast};

use crate::{
    discord_config::DiscordConfig,
    discord_ipc::{
        OP_CLOSE, OP_FRAME, OP_PING, OP_PONG, connect_pipe, handshake, read_frame, write_frame,
    },
};

const MAX_NOTIFICATIONS: usize = 10;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscordNotification {
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DiscordState {
    pub configured: bool,
    pub connected: bool,
    pub muted: bool,
    pub deafened: bool,
    pub channel_name: String,
    pub notifications: Vec<DiscordNotification>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Clone)]
pub struct DiscordHandle {
    pub state: Arc<RwLock<DiscordState>>,
    pipe_writer: Arc<Mutex<Option<std::fs::File>>>,
}

impl DiscordHandle {
    pub fn spawn(config_path: PathBuf, tx: broadcast::Sender<String>) -> Self {
        let state = Arc::new(RwLock::new(DiscordState::default()));
        let pipe_writer: Arc<Mutex<Option<std::fs::File>>> = Arc::new(Mutex::new(None));

        let st_clone = state.clone();
        let writer_clone = pipe_writer.clone();

        thread::spawn(move || {
            loop {
                let mut cfg = DiscordConfig::load(&config_path);
                if !cfg.is_configured() {
                    update_state(&st_clone, &tx, |s| {
                        s.configured = false;
                        s.connected = false;
                        s.last_error = Some("discord.json missing client_id/client_secret".into());
                    });
                    thread::sleep(Duration::from_secs(10));
                    continue;
                }

                update_state(&st_clone, &tx, |s| {
                    s.configured = true;
                    s.last_error = None;
                });

                if let Err(e) = run_session(&config_path, &mut cfg, &st_clone, &writer_clone, &tx) {
                    if let Ok(mut guard) = writer_clone.lock() {
                        *guard = None;
                    }
                    update_state(&st_clone, &tx, |s| {
                        s.connected = false;
                        s.last_error = Some(e);
                    });
                }
                thread::sleep(Duration::from_secs(5));
            }
        });

        Self { state, pipe_writer }
    }

    pub async fn toggle_mute(&self) -> Result<(), String> {
        let next = !self.state.read().await.muted;
        self.send_voice_settings(json!({ "mute": next }))
    }

    pub async fn toggle_deafen(&self) -> Result<(), String> {
        let next = !self.state.read().await.deafened;
        self.send_voice_settings(json!({ "deaf": next }))
    }

    fn send_voice_settings(&self, args: Value) -> Result<(), String> {
        let mut guard = self
            .pipe_writer
            .lock()
            .map_err(|_| "discord writer lock poisoned".to_string())?;
        let Some(file) = guard.as_mut() else {
            return Err("discord is not connected".into());
        };
        let cmd = json!({
            "cmd": "SET_VOICE_SETTINGS",
            "args": args,
            "nonce": "remote-deck-voice",
        });
        write_frame(file, OP_FRAME, &cmd)
    }
}

#[cfg(test)]
impl DiscordHandle {
    pub fn test_handle() -> Self {
        Self {
            state: Arc::new(RwLock::new(DiscordState::default())),
            pipe_writer: Arc::new(Mutex::new(None)),
        }
    }
}

fn update_state(
    state: &Arc<RwLock<DiscordState>>,
    tx: &broadcast::Sender<String>,
    mutate: impl FnOnce(&mut DiscordState),
) {
    let mut guard = state.blocking_write();
    mutate(&mut guard);
    let payload = json!({
        "event": "discord_state",
        "state": &*guard,
    });
    let _ = tx.send(payload.to_string());
}

fn exchange_code(cfg: &DiscordConfig, code: &str) -> Result<String, String> {
    let token_url = concat!("https", "://discord.com/api/oauth2/token");
    let resp: Value = ureq::post(token_url)
        .send_form(&[
            ("client_id", cfg.client_id.as_str()),
            ("client_secret", cfg.client_secret.as_str()),
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", cfg.redirect_uri.as_str()),
        ])
        .map_err(|e| format!("token exchange failed: {e}"))?
        .into_json()
        .map_err(|e| format!("token response parse failed: {e}"))?;

    resp.get("access_token")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| format!("missing access_token in response: {resp}"))
}

fn authorize_and_get_token(
    pipe: &mut std::fs::File,
    cfg: &mut DiscordConfig,
    config_path: &Path,
) -> Result<String, String> {
    let req = json!({
        "cmd": "AUTHORIZE",
        "args": {
            "client_id": cfg.client_id,
            "scopes": ["rpc", "rpc.notifications.read"],
        },
        "nonce": "remote-deck-auth",
    });
    write_frame(pipe, OP_FRAME, &req)?;

    let (_, resp) = read_frame(pipe)?;
    if resp.get("evt").and_then(|v| v.as_str()) == Some("ERROR") {
        return Err(format!("discord authorize denied: {resp}"));
    }
    let code = resp
        .pointer("/data/code")
        .and_then(|v| v.as_str())
        .ok_or_else(|| format!("missing oauth code in discord response: {resp}"))?;

    let token = exchange_code(cfg, code)?;
    cfg.access_token = Some(token.clone());
    let _ = cfg.save(config_path);
    Ok(token)
}

fn subscribe(pipe: &mut std::fs::File, evt: &str) -> Result<(), String> {
    let req = json!({
        "cmd": "SUBSCRIBE",
        "evt": evt,
        "nonce": format!("sub-{evt}"),
    });
    write_frame(pipe, OP_FRAME, &req)
}

fn run_session(
    config_path: &Path,
    cfg: &mut DiscordConfig,
    state: &Arc<RwLock<DiscordState>>,
    pipe_writer: &Arc<Mutex<Option<std::fs::File>>>,
    tx: &broadcast::Sender<String>,
) -> Result<(), String> {
    let mut pipe = connect_pipe()?;
    let _ = handshake(&mut pipe, &cfg.client_id)?;

    let token = match cfg.access_token.clone() {
        Some(t) if !t.trim().is_empty() => t,
        _ => authorize_and_get_token(&mut pipe, cfg, config_path)?,
    };

    let auth = json!({
        "cmd": "AUTHENTICATE",
        "args": { "access_token": token },
        "nonce": "remote-deck-authn",
    });
    write_frame(&mut pipe, OP_FRAME, &auth)?;
    let (_, auth_resp) = read_frame(&mut pipe)?;
    if auth_resp.get("evt").and_then(|v| v.as_str()) == Some("ERROR") {
        cfg.access_token = None;
        let _ = cfg.save(config_path);
        return Err("saved access_token rejected; will re-authorize".into());
    }

    let writer_dup = pipe
        .try_clone()
        .map_err(|e| format!("failed to clone pipe handle: {e}"))?;
    if let Ok(mut guard) = pipe_writer.lock() {
        *guard = Some(writer_dup);
    }

    subscribe(&mut pipe, "VOICE_SETTINGS_UPDATE")?;
    subscribe(&mut pipe, "VOICE_CHANNEL_SELECT")?;
    subscribe(&mut pipe, "NOTIFICATION_CREATE")?;

    let _ = write_frame(
        &mut pipe,
        OP_FRAME,
        &json!({ "cmd": "GET_VOICE_SETTINGS", "nonce": "init-voice" }),
    );
    let _ = write_frame(
        &mut pipe,
        OP_FRAME,
        &json!({ "cmd": "GET_SELECTED_VOICE_CHANNEL", "nonce": "init-chan" }),
    );

    update_state(state, tx, |s| {
        s.connected = true;
        s.last_error = None;
    });

    loop {
        let (op, msg) = read_frame(&mut pipe)?;
        if op == OP_CLOSE {
            return Err("discord closed ipc pipe".into());
        }
        if op == OP_PING {
            write_frame(&mut pipe, OP_PONG, &msg)?;
            continue;
        }
        apply_rpc_event(&msg, state, tx);
    }
}

pub fn apply_rpc_event(
    msg: &Value,
    state: &Arc<RwLock<DiscordState>>,
    tx: &broadcast::Sender<String>,
) {
    let evt = msg.get("evt").and_then(|v| v.as_str()).unwrap_or("");
    let cmd = msg.get("cmd").and_then(|v| v.as_str()).unwrap_or("");

    if evt == "VOICE_SETTINGS_UPDATE" || cmd == "GET_VOICE_SETTINGS" {
        if let Some(data) = msg.get("data") {
            let muted = data.get("mute").and_then(|v| v.as_bool());
            let deafened = data.get("deaf").and_then(|v| v.as_bool());
            update_state(state, tx, |s| {
                if let Some(m) = muted {
                    s.muted = m;
                }
                if let Some(d) = deafened {
                    s.deafened = d;
                }
            });
        }
    } else if evt == "VOICE_CHANNEL_SELECT" || cmd == "GET_SELECTED_VOICE_CHANNEL" {
        let name = msg
            .pointer("/data/name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        update_state(state, tx, |s| {
            s.channel_name = name;
        });
    } else if evt == "NOTIFICATION_CREATE"
        && let Some(data) = msg.get("data")
    {
        let title = data
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("Discord")
            .to_string();
        let body = data
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        update_state(state, tx, |s| {
            s.notifications
                .insert(0, DiscordNotification { title, body });
            s.notifications.truncate(MAX_NOTIFICATIONS);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_voice_and_notification_state() {
        let state = Arc::new(RwLock::new(DiscordState::default()));
        let (tx, _rx) = broadcast::channel::<String>(8);

        let voice = json!({
            "evt": "VOICE_SETTINGS_UPDATE",
            "data": { "mute": true, "deaf": false }
        });
        apply_rpc_event(&voice, &state, &tx);

        let notif = json!({
            "evt": "NOTIFICATION_CREATE",
            "data": { "title": "Alex", "body": "Ready to play?" }
        });
        apply_rpc_event(&notif, &state, &tx);

        let guard = state.blocking_read();
        assert!(guard.muted);
        assert!(!guard.deafened);
        assert_eq!(guard.notifications.len(), 1);
        assert_eq!(guard.notifications[0].title, "Alex");
    }
}
