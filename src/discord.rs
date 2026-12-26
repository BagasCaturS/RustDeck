use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{RwLock, broadcast};

use crate::{
    discord_config::DiscordConfig,
    discord_ipc::{
        OP_CLOSE, OP_FRAME, OP_PING, OP_PONG, connect_pipe, handshake, pipe_has_data, read_frame,
        write_frame,
    },
};

const MAX_NOTIFICATIONS: usize = 10;
const MAX_ONLINE_FRIENDS: usize = 20;
const REQUIRED_SCOPES: [&str; 4] = [
    "rpc",
    "rpc.notifications.read",
    "rpc.voice.read",
    "rpc.voice.write",
];
const REQUESTED_SCOPES: [&str; 5] = [
    "rpc",
    "rpc.notifications.read",
    "rpc.voice.read",
    "rpc.voice.write",
    "relationships.read",
];
static NEXT_NONCE: AtomicU64 = AtomicU64::new(1);
const REAUTH_MESSAGE: &str = "Discord re-authorization requested; approve the Discord prompt.";

enum DiscordCommand {
    Rpc(Value),
    Reauthorize,
}

fn next_nonce(prefix: &str) -> String {
    format!("{prefix}-{}", NEXT_NONCE.fetch_add(1, Ordering::Relaxed))
}

fn missing_required_scopes(scopes: &[Value]) -> Vec<&'static str> {
    REQUIRED_SCOPES
        .iter()
        .copied()
        .filter(|need| !scopes.iter().any(|v| v.as_str() == Some(*need)))
        .collect()
}

fn has_scope(scopes: &[Value], scope: &str) -> bool {
    scopes.iter().any(|v| v.as_str() == Some(scope))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscordNotification {
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscordFriend {
    pub id: String,
    pub name: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub activity: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DiscordState {
    pub configured: bool,
    pub connected: bool,
    pub muted: bool,
    pub deafened: bool,
    pub channel_name: String,
    pub notifications: Vec<DiscordNotification>,
    pub online_friends: Vec<DiscordFriend>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub friends_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Clone)]
pub struct DiscordHandle {
    pub state: Arc<RwLock<DiscordState>>,
    command_tx: Arc<Mutex<Option<mpsc::Sender<DiscordCommand>>>>,
    reauth: Arc<AtomicBool>,
}

fn allow_authorize_once(
    explicit_reauth: bool,
    has_token: bool,
    auto_auth_pending: &mut bool,
) -> bool {
    if explicit_reauth || (!has_token && *auto_auth_pending) {
        *auto_auth_pending = false;
        true
    } else {
        false
    }
}

impl DiscordHandle {
    pub fn spawn(config_path: PathBuf, tx: broadcast::Sender<String>) -> Self {
        let state = Arc::new(RwLock::new(DiscordState::default()));
        let command_tx: Arc<Mutex<Option<mpsc::Sender<DiscordCommand>>>> =
            Arc::new(Mutex::new(None));
        let reauth = Arc::new(AtomicBool::new(false));

        let st_clone = state.clone();
        let command_clone = command_tx.clone();
        let reauth_clone = reauth.clone();

        thread::spawn(move || {
            let mut auto_auth_pending = true;
            let mut waiting_for_auth = false;
            loop {
                let mut cfg = DiscordConfig::load(&config_path);
                let explicit_reauth = reauth_clone.swap(false, Ordering::SeqCst);
                if explicit_reauth && cfg.is_configured() {
                    cfg.access_token = None;
                    let _ = cfg.save(&config_path);
                }
                if !cfg.is_configured() {
                    update_state(&st_clone, &tx, |s| {
                        s.configured = false;
                        s.connected = false;
                        s.last_error = Some("discord.json missing client_id/client_secret".into());
                    });
                    thread::sleep(Duration::from_secs(10));
                    continue;
                }

                let has_token = cfg
                    .access_token
                    .as_deref()
                    .is_some_and(|token| !token.trim().is_empty());
                let allow_authorize =
                    allow_authorize_once(explicit_reauth, has_token, &mut auto_auth_pending);
                if !has_token && !allow_authorize {
                    if !waiting_for_auth {
                        update_state(&st_clone, &tx, |s| {
                            s.configured = true;
                            s.connected = false;
                            if s.last_error.is_none() {
                                s.last_error = Some(
                                    "Discord authorization required; click Authorize Discord."
                                        .into(),
                                );
                            }
                        });
                        waiting_for_auth = true;
                    }
                    thread::sleep(Duration::from_millis(500));
                    continue;
                }
                waiting_for_auth = false;

                update_state(&st_clone, &tx, |s| {
                    s.configured = true;
                    s.last_error = None;
                });

                let mut fast_retry = false;
                if let Err(e) = run_session(
                    &config_path,
                    &mut cfg,
                    &st_clone,
                    &command_clone,
                    &tx,
                    allow_authorize,
                    &reauth_clone,
                ) {
                    if let Ok(mut guard) = command_clone.lock() {
                        *guard = None;
                    }
                    fast_retry = e == REAUTH_MESSAGE;
                    update_state(&st_clone, &tx, |s| {
                        s.connected = false;
                        s.last_error = Some(e);
                    });
                }
                thread::sleep(if fast_retry {
                    Duration::from_millis(400)
                } else {
                    Duration::from_secs(5)
                });
            }
        });

        Self {
            state,
            command_tx,
            reauth,
        }
    }

    pub async fn request_reauth(&self) -> Result<(), String> {
        if !self.state.read().await.configured {
            return Err("Discord is not configured; save client_id/client_secret first".into());
        }
        self.reauth.store(true, Ordering::SeqCst);
        if let Ok(guard) = self.command_tx.lock()
            && let Some(sender) = guard.as_ref()
        {
            let _ = sender.send(DiscordCommand::Reauthorize);
        }
        Ok(())
    }

    pub async fn toggle_mute(&self) -> Result<(), String> {
        let next = {
            let guard = self.state.read().await;
            !guard.muted
        };
        self.send_voice_settings(json!({ "mute": next }))
    }

    pub async fn toggle_deafen(&self) -> Result<(), String> {
        let next = {
            let guard = self.state.read().await;
            !guard.deafened
        };
        self.send_voice_settings(json!({ "deaf": next }))
    }

    fn send_voice_settings(&self, args: Value) -> Result<(), String> {
        let guard = self
            .command_tx
            .lock()
            .map_err(|_| "discord command lock poisoned".to_string())?;
        let Some(sender) = guard.as_ref() else {
            return Err("discord is not connected".into());
        };
        let cmd = json!({
            "cmd": "SET_VOICE_SETTINGS",
            "args": args,
            "nonce": next_nonce("remote-deck-voice"),
        });
        sender
            .send(DiscordCommand::Rpc(cmd))
            .map_err(|_| "discord command queue closed".into())
    }
}

#[cfg(test)]
impl DiscordHandle {
    pub fn test_handle() -> Self {
        Self {
            state: Arc::new(RwLock::new(DiscordState::default())),
            command_tx: Arc::new(Mutex::new(None)),
            reauth: Arc::new(AtomicBool::new(false)),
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
            "scopes": REQUESTED_SCOPES,
        },
        "nonce": next_nonce("remote-deck-auth"),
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
        "nonce": next_nonce(&format!("sub-{evt}")),
    });
    write_frame(pipe, OP_FRAME, &req)
}

fn run_session(
    config_path: &Path,
    cfg: &mut DiscordConfig,
    state: &Arc<RwLock<DiscordState>>,
    command_tx: &Arc<Mutex<Option<mpsc::Sender<DiscordCommand>>>>,
    tx: &broadcast::Sender<String>,
    allow_authorize: bool,
    reauth: &AtomicBool,
) -> Result<(), String> {
    let mut pipe = connect_pipe()?;
    let _ = handshake(&mut pipe, &cfg.client_id)?;

    let existing_token = cfg
        .access_token
        .clone()
        .filter(|token| !token.trim().is_empty());
    let fresh_auth = existing_token.is_none();
    let token = match existing_token {
        Some(token) => token,
        None if allow_authorize => {
            let result = authorize_and_get_token(&mut pipe, cfg, config_path);
            reauth.store(false, Ordering::SeqCst);
            result?
        }
        None => return Err("Discord authorization required; click Authorize Discord.".into()),
    };

    let auth = json!({
        "cmd": "AUTHENTICATE",
        "args": { "access_token": token },
        "nonce": next_nonce("remote-deck-authn"),
    });
    write_frame(&mut pipe, OP_FRAME, &auth)?;
    let (_, auth_resp) = read_frame(&mut pipe)?;
    if auth_resp.get("evt").and_then(|v| v.as_str()) == Some("ERROR") {
        cfg.access_token = None;
        let _ = cfg.save(config_path);
        return Err(format!(
            "Discord rejected the saved access token ({auth_resp}); click Authorize Discord to retry."
        ));
    }
    let has_friends_scope = auth_resp
        .pointer("/data/scopes")
        .and_then(|v| v.as_array())
        .map(|scopes| has_scope(scopes, "relationships.read"))
        .unwrap_or(false);

    if let Some(scopes) = auth_resp.pointer("/data/scopes").and_then(|v| v.as_array()) {
        let missing = missing_required_scopes(scopes);
        if !missing.is_empty() {
            cfg.access_token = None;
            let _ = cfg.save(config_path);
            return Err(format!(
                "saved access_token is missing scopes ({}); click Authorize Discord to retry.",
                missing.join(", ")
            ));
        }
    }

    let (cmd_sender, cmd_receiver) = mpsc::channel::<DiscordCommand>();
    if let Ok(mut guard) = command_tx.lock() {
        *guard = Some(cmd_sender);
    }

    subscribe(&mut pipe, "VOICE_SETTINGS_UPDATE")?;
    subscribe(&mut pipe, "VOICE_CHANNEL_SELECT")?;
    subscribe(&mut pipe, "NOTIFICATION_CREATE")?;

    let _ = write_frame(
        &mut pipe,
        OP_FRAME,
        &json!({ "cmd": "GET_VOICE_SETTINGS", "nonce": next_nonce("init-voice") }),
    );
    let _ = write_frame(
        &mut pipe,
        OP_FRAME,
        &json!({
            "cmd": "GET_SELECTED_VOICE_CHANNEL",
            "nonce": next_nonce("init-chan"),
        }),
    );

    if has_friends_scope {
        let _ = subscribe(&mut pipe, "RELATIONSHIP_UPDATE");
        let _ = write_frame(
            &mut pipe,
            OP_FRAME,
            &json!({
                "cmd": "GET_RELATIONSHIPS",
                "nonce": next_nonce("init-friends"),
            }),
        );
    }

    update_state(state, tx, |s| {
        s.connected = true;
        s.last_error = None;
        s.friends_error = if has_friends_scope {
            None
        } else if fresh_auth {
            Some("Discord did not grant relationships.read; online friends are unavailable.".into())
        } else {
            Some("Re-authorize Discord to enable online friends (relationships.read).".into())
        };
        if !has_friends_scope {
            s.online_friends.clear();
        }
    });

    loop {
        while let Ok(cmd) = cmd_receiver.try_recv() {
            match cmd {
                DiscordCommand::Rpc(value) => write_frame(&mut pipe, OP_FRAME, &value)?,
                DiscordCommand::Reauthorize => {
                    cfg.access_token = None;
                    let _ = cfg.save(config_path);
                    return Err(REAUTH_MESSAGE.into());
                }
            }
        }
        if !pipe_has_data(&pipe)? {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        let (op, msg) = read_frame(&mut pipe)?;
        if op == OP_CLOSE {
            return Err("discord closed ipc pipe".into());
        }
        if op == OP_PING {
            write_frame(&mut pipe, OP_PONG, &msg)?;
            continue;
        }
        if msg.get("evt").and_then(|v| v.as_str()) == Some("VOICE_CHANNEL_SELECT")
            && msg
                .pointer("/data/channel_id")
                .and_then(|v| v.as_str())
                .is_some_and(|cid| !cid.is_empty())
        {
            let _ = write_frame(
                &mut pipe,
                OP_FRAME,
                &json!({
                    "cmd": "GET_SELECTED_VOICE_CHANNEL",
                    "nonce": next_nonce("chan-refresh"),
                }),
            );
        }
        apply_rpc_event(&msg, state, tx);
    }
}

fn friend_status_rank(status: &str) -> u8 {
    match status {
        "online" => 0,
        "idle" => 1,
        "dnd" => 2,
        _ => 3,
    }
}

fn sort_and_trim_friends(friends: &mut Vec<DiscordFriend>) {
    friends.sort_by(|a, b| {
        friend_status_rank(&a.status)
            .cmp(&friend_status_rank(&b.status))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    friends.truncate(MAX_ONLINE_FRIENDS);
}

fn parse_friend(item: &Value) -> Option<(String, Option<DiscordFriend>)> {
    let rel_type = item.get("type").and_then(|v| v.as_u64()).unwrap_or(0);
    let user = item.get("user")?;
    let id = user.get("id").and_then(|v| v.as_str())?.to_string();
    if rel_type != 1 {
        return Some((id, None));
    }
    let status = item
        .pointer("/presence/status")
        .and_then(|v| v.as_str())
        .unwrap_or("offline")
        .to_lowercase();
    if !matches!(status.as_str(), "online" | "idle" | "dnd") {
        return Some((id, None));
    }
    let name = user
        .get("global_name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| user.get("username").and_then(|v| v.as_str()))
        .unwrap_or("Friend")
        .to_string();
    let activity = item
        .pointer("/presence/activities/0/name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Some((
        id.clone(),
        Some(DiscordFriend {
            id,
            name,
            status,
            activity,
        }),
    ))
}

pub fn apply_rpc_event(
    msg: &Value,
    state: &Arc<RwLock<DiscordState>>,
    tx: &broadcast::Sender<String>,
) {
    let evt = msg.get("evt").and_then(|v| v.as_str()).unwrap_or("");
    let cmd = msg.get("cmd").and_then(|v| v.as_str()).unwrap_or("");
    let nonce = msg.get("nonce").and_then(|v| v.as_str()).unwrap_or("");

    if evt == "ERROR" {
        let code = msg
            .pointer("/data/code")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let message = msg
            .pointer("/data/message")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown RPC error");
        let err = format!("Discord RPC error {code} ({cmd}): {message}");
        let is_friends_err = cmd == "GET_RELATIONSHIPS"
            || nonce.starts_with("init-friends")
            || nonce.starts_with("sub-RELATIONSHIP_UPDATE");
        update_state(state, tx, |s| {
            if is_friends_err {
                s.friends_error = Some(err);
            } else {
                s.last_error = Some(err);
            }
        });
    } else if evt == "VOICE_SETTINGS_UPDATE"
        || evt == "VOICE_SETTINGS_UPDATE_2"
        || cmd == "GET_VOICE_SETTINGS"
        || cmd == "SET_VOICE_SETTINGS"
        || cmd == "SET_VOICE_SETTINGS_2"
    {
        if let Some(data) = msg.get("data") {
            let muted = data
                .get("mute")
                .or_else(|| data.get("self_mute"))
                .and_then(|v| v.as_bool());
            let deafened = data
                .get("deaf")
                .or_else(|| data.get("self_deaf"))
                .and_then(|v| v.as_bool());
            if muted.is_some() || deafened.is_some() {
                update_state(state, tx, |s| {
                    if let Some(m) = muted {
                        s.muted = m;
                    }
                    if let Some(d) = deafened {
                        s.deafened = d;
                    }
                    s.last_error = None;
                });
            }
        }
    } else if evt == "VOICE_CHANNEL_SELECT" {
        if let Some(name) = msg.pointer("/data/name").and_then(|v| v.as_str()) {
            let name = name.to_string();
            update_state(state, tx, |s| {
                s.channel_name = name;
            });
        } else if msg
            .pointer("/data/channel_id")
            .and_then(|v| v.as_str())
            .is_none_or(|cid| cid.is_empty())
        {
            update_state(state, tx, |s| {
                s.channel_name.clear();
            });
        }
    } else if cmd == "GET_SELECTED_VOICE_CHANNEL" {
        let name = msg
            .pointer("/data/name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        update_state(state, tx, |s| {
            s.channel_name = name;
        });
    } else if cmd == "GET_RELATIONSHIPS" {
        let mut friends = Vec::new();
        if let Some(items) = msg
            .pointer("/data/relationships")
            .and_then(|v| v.as_array())
        {
            for item in items {
                if let Some((_, Some(friend))) = parse_friend(item) {
                    friends.push(friend);
                }
            }
        }
        sort_and_trim_friends(&mut friends);
        update_state(state, tx, |s| {
            s.online_friends = friends;
            s.friends_error = None;
        });
    } else if evt == "RELATIONSHIP_UPDATE"
        && let Some(data) = msg.get("data")
        && let Some((id, maybe_friend)) = parse_friend(data)
    {
        update_state(state, tx, |s| {
            s.online_friends.retain(|f| f.id != id);
            if let Some(friend) = maybe_friend {
                s.online_friends.push(friend);
            }
            sort_and_trim_friends(&mut s.online_friends);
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

    #[test]
    fn applies_voice_command_response_v2_event_and_errors() {
        let state = Arc::new(RwLock::new(DiscordState::default()));
        let (tx, _rx) = broadcast::channel::<String>(8);

        let response = json!({
            "cmd": "SET_VOICE_SETTINGS",
            "data": { "mute": true, "deaf": false }
        });
        apply_rpc_event(&response, &state, &tx);
        assert!(state.blocking_read().muted);

        let v2 = json!({
            "evt": "VOICE_SETTINGS_UPDATE_2",
            "data": { "self_mute": false, "self_deaf": true }
        });
        apply_rpc_event(&v2, &state, &tx);
        let guard = state.blocking_read();
        assert!(!guard.muted);
        assert!(guard.deafened);
        drop(guard);

        let err = json!({
            "evt": "ERROR",
            "cmd": "SET_VOICE_SETTINGS",
            "data": { "code": 4006, "message": "Invalid permissions" }
        });
        apply_rpc_event(&err, &state, &tx);
        let err_text = state.blocking_read().last_error.clone().unwrap_or_default();
        assert!(err_text.contains("4006"));
        assert!(err_text.contains("SET_VOICE_SETTINGS"));
    }

    #[test]
    fn checks_required_voice_scopes() {
        let old = vec![json!("rpc"), json!("rpc.notifications.read")];
        assert_eq!(
            missing_required_scopes(&old),
            vec!["rpc.voice.read", "rpc.voice.write"]
        );
        let full: Vec<Value> = REQUIRED_SCOPES.iter().map(|s| json!(s)).collect();
        assert!(missing_required_scopes(&full).is_empty());
    }

    #[test]
    fn authorization_attempts_are_single_shot() {
        let mut auto_pending = true;
        assert!(allow_authorize_once(false, false, &mut auto_pending));
        assert!(!allow_authorize_once(false, false, &mut auto_pending));
        assert!(!allow_authorize_once(false, true, &mut auto_pending));

        let mut auto_pending = true;
        assert!(allow_authorize_once(true, true, &mut auto_pending));
        assert!(!auto_pending);
        assert!(!allow_authorize_once(false, true, &mut auto_pending));
    }

    #[tokio::test]
    async fn reauth_request_sets_flag_only_when_configured() {
        let handle = DiscordHandle::test_handle();
        assert!(handle.request_reauth().await.is_err());
        assert!(!handle.reauth.load(Ordering::SeqCst));

        handle.state.write().await.configured = true;
        assert!(handle.request_reauth().await.is_ok());
        assert!(handle.reauth.load(Ordering::SeqCst));
    }

    #[test]
    fn preserves_or_clears_voice_channel_on_select() {
        let state = Arc::new(RwLock::new(DiscordState::default()));
        let (tx, _rx) = broadcast::channel::<String>(8);

        apply_rpc_event(
            &json!({ "cmd": "GET_SELECTED_VOICE_CHANNEL", "data": { "name": "Squad" } }),
            &state,
            &tx,
        );
        assert_eq!(state.blocking_read().channel_name, "Squad");

        // Joining/switching sends channel_id without name; don't blank prematurely.
        apply_rpc_event(
            &json!({ "evt": "VOICE_CHANNEL_SELECT", "data": { "channel_id": "123" } }),
            &state,
            &tx,
        );
        assert_eq!(state.blocking_read().channel_name, "Squad");

        // Leaving sends null channel_id; clear immediately.
        apply_rpc_event(
            &json!({ "evt": "VOICE_CHANNEL_SELECT", "data": { "channel_id": null } }),
            &state,
            &tx,
        );
        assert_eq!(state.blocking_read().channel_name, "");
    }

    #[test]
    fn parses_and_updates_online_friends() {
        let state = Arc::new(RwLock::new(DiscordState::default()));
        let (tx, _rx) = broadcast::channel::<String>(8);

        apply_rpc_event(
            &json!({
                "cmd": "GET_RELATIONSHIPS",
                "data": {
                    "relationships": [
                        {
                            "type": 1,
                            "user": { "id": "1", "username": "zoe", "global_name": "Zoe" },
                            "presence": { "status": "idle", "activities": [] }
                        },
                        {
                            "type": 1,
                            "user": { "id": "2", "username": "alex" },
                            "presence": { "status": "online", "activities": [{ "name": "Valorant" }] }
                        },
                        {
                            "type": 1,
                            "user": { "id": "3", "username": "offline_guy" },
                            "presence": { "status": "offline" }
                        },
                        {
                            "type": 2,
                            "user": { "id": "4", "username": "blocked_guy" },
                            "presence": { "status": "online" }
                        }
                    ]
                }
            }),
            &state,
            &tx,
        );
        {
            let guard = state.blocking_read();
            assert_eq!(guard.online_friends.len(), 2);
            assert_eq!(guard.online_friends[0].name, "alex");
            assert_eq!(guard.online_friends[0].activity, "Valorant");
            assert_eq!(guard.online_friends[1].name, "Zoe");
        }

        // Going offline removes friend via RELATIONSHIP_UPDATE
        apply_rpc_event(
            &json!({
                "evt": "RELATIONSHIP_UPDATE",
                "data": {
                    "type": 1,
                    "user": { "id": "2", "username": "alex" },
                    "presence": { "status": "offline" }
                }
            }),
            &state,
            &tx,
        );
        assert_eq!(state.blocking_read().online_friends.len(), 1);
        assert_eq!(state.blocking_read().online_friends[0].id, "1");
    }
}
