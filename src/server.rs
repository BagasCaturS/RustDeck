use std::{
    collections::hash_map::RandomState,
    fs,
    hash::{BuildHasher, Hasher},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{
        ConnectInfo, Path as AxumPath, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{StatusCode, header},
    response::{Html, IntoResponse},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use tokio::sync::{RwLock, broadcast};

use crate::{
    actions,
    discord::DiscordHandle,
    discord_config::DiscordConfig,
    layout::{LayoutConfig, save_layout, validate_sequence, write_atomic},
    media::MediaHandle,
    protocol::{CommandResponse, parse_command},
    windows_list::WindowsHandle,
};

const INDEX_HTML: &str = include_str!("index.html");
const EDITOR_HTML: &str = include_str!("editor.html");

pub const DEFAULT_PORT: u16 = 8080;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkConfig {
    pub port: u16,
    #[serde(default)]
    pub selected_ip: Option<String>,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            selected_ip: None,
        }
    }
}

pub fn load_network_config(path: &Path) -> NetworkConfig {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<NetworkConfig>(&raw).ok())
        .filter(|cfg| cfg.port >= 1024)
        .unwrap_or_default()
}

fn save_network_config(path: &Path, cfg: &NetworkConfig) -> Result<(), String> {
    let body = serde_json::to_string_pretty(cfg).map_err(|e| format!("serialize failed: {e}"))?;
    write_atomic(path, &body, false)
}

pub fn list_lan_ips() -> Vec<String> {
    let mut ips = Vec::new();
    if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
        for (_name, ip) in ifaces {
            if let IpAddr::V4(v4) = ip
                && !v4.is_loopback()
                && !v4.is_link_local()
            {
                let s = v4.to_string();
                if !ips.contains(&s) {
                    ips.push(s);
                }
            }
        }
    }
    if ips.is_empty() {
        let fallback = local_ip_address::local_ip().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        ips.push(fallback.to_string());
    }
    ips
}

pub fn resolve_display_ip(cfg: &NetworkConfig, available_ips: &[String]) -> String {
    // Audit fix: only trust saved selected_ip if that adapter IP still exists.
    if let Some(ip) = cfg.selected_ip.as_deref()
        && ip.parse::<Ipv4Addr>().is_ok()
        && available_ips.iter().any(|a| a == ip)
    {
        return ip.to_string();
    }
    local_ip_address::local_ip()
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
        .to_string()
}

#[derive(Clone)]
pub struct AppState {
    pub layout: Arc<RwLock<LayoutConfig>>,
    pub layout_path: PathBuf,
    pub auth_token: Arc<RwLock<String>>,
    pub auth_path: PathBuf,
    pub discord_path: PathBuf,
    pub network: Arc<RwLock<NetworkConfig>>,
    pub network_path: PathBuf,
    pub bound_port: u16,
    pub editor_url: String,
    pub tx: broadcast::Sender<String>,
    pub discord: DiscordHandle,
    pub media: MediaHandle,
    pub windows: WindowsHandle,
}

#[derive(Serialize, Deserialize)]
struct AuthFile {
    token: String,
}

#[derive(Deserialize)]
struct AuthQuery {
    token: Option<String>,
}

#[derive(Serialize)]
struct DiscordConfigPublic {
    configured: bool,
    client_id: String,
    redirect_uri: String,
}

#[derive(Deserialize)]
struct DiscordConfigUpdate {
    client_id: String,
    #[serde(default)]
    client_secret: String,
}

#[derive(Serialize)]
struct AppInfo {
    app_name: &'static str,
    version: &'static str,
    pid: u32,
    port: u16,
    bound_port: u16,
    selected_ip: String,
    available_ips: Vec<String>,
    firewall_ok: bool,
    firewall_note: String,
    remote_url: String,
    editor_url: String,
    layout_path: String,
    qr_svg: Option<String>,
}

#[derive(Deserialize)]
struct NetworkUpdateRequest {
    port: u16,
    #[serde(default)]
    selected_ip: Option<String>,
}

#[derive(Serialize)]
struct NetworkUpdateResponse {
    ok: bool,
    restart_required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

// shortcut: RandomState uses OS-seeded SipHash; swap to BCryptGenRandom if strict CSPRNG audit is needed
pub fn generate_token() -> String {
    let mut out = String::with_capacity(32);
    for _ in 0..2 {
        let mut h = RandomState::new().build_hasher();
        h.write_u32(std::process::id());
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

pub fn load_or_create_token(path: &Path) -> String {
    if let Ok(raw) = fs::read_to_string(path)
        && let Ok(parsed) = serde_json::from_str::<AuthFile>(&raw)
        && parsed.token.len() >= 16
    {
        return parsed.token;
    }
    let token = generate_token();
    let _ = save_token(path, &token);
    token
}

fn save_token(path: &Path, token: &str) -> Result<(), String> {
    let body = serde_json::to_string_pretty(&AuthFile {
        token: token.into(),
    })
    .map_err(|e| format!("serialize failed: {e}"))?;
    write_atomic(path, &body, false)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

async fn is_authorized(addr: SocketAddr, query: &AuthQuery, state: &AppState) -> bool {
    if addr.ip().is_loopback() {
        return true;
    }
    let expected = state.auth_token.read().await;
    let provided = query.token.as_deref().unwrap_or("");
    constant_time_eq(provided.as_bytes(), expected.as_bytes())
}

#[cfg(target_os = "windows")]
fn check_firewall_status(port: u16) -> (bool, String) {
    let out = std::process::Command::new("netsh")
        .args(["advfirewall", "firewall", "show", "rule", "name=RemoteDeck"])
        .output();
    match out {
        Ok(o) if o.status.success() => (true, "Firewall rule found for RemoteDeck.".into()),
        _ => (
            false,
            format!(
                "No inbound rule named RemoteDeck found. If your phone cannot connect, run in Admin PowerShell: New-NetFirewallRule -DisplayName \"RemoteDeck\" -Direction Inbound -Action Allow -Protocol TCP -LocalPort {port} -Profile Private"
            ),
        ),
    }
}

#[cfg(not(target_os = "windows"))]
fn check_firewall_status(_port: u16) -> (bool, String) {
    (true, "Firewall check applies to Windows only.".into())
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/editor", get(editor))
        .route("/manifest.json", get(manifest_json))
        .route("/icon.svg", get(icon_svg))
        .route("/health", get(health))
        .route("/discord/callback", get(discord_callback))
        .route("/api/info", get(get_info))
        .route("/api/autostart", get(get_autostart).post(set_autostart_api))
        .route("/api/auth/regenerate", post(regenerate_auth))
        .route("/api/network", post(update_network))
        .route("/api/discord", get(get_discord))
        .route(
            "/api/discord/config",
            get(get_discord_config).post(save_discord_config),
        )
        .route("/api/media", get(get_media))
        .route("/api/media/art", get(get_media_art))
        .route("/api/windows", get(get_windows))
        .route("/api/window-icon/{hwnd}", get(get_window_icon))
        .route("/api/layout", get(get_layout).put(put_layout))
        .route("/ws", get(ws_handler))
        .with_state(state)
}

async fn index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

async fn editor() -> Html<&'static str> {
    Html(EDITOR_HTML)
}

async fn manifest_json() -> impl IntoResponse {
    let body = r##"{"name":"RemoteDeck","short_name":"RemoteDeck","start_url":"/","display":"standalone","background_color":"#0b0a0c","theme_color":"#0b0a0c","icons":[{"src":"/icon.svg","sizes":"any","type":"image/svg+xml","purpose":"any"}]}"##;
    ([(header::CONTENT_TYPE, "application/manifest+json")], body)
}

async fn icon_svg() -> impl IntoResponse {
    const ICON_SVG: &str = include_str!("../assets/icon.svg");
    (
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        ICON_SVG,
    )
}

async fn health() -> &'static str {
    "ok"
}

#[derive(Serialize, Deserialize)]
struct AutostartState {
    enabled: bool,
}

#[cfg(target_os = "windows")]
fn is_autostart_enabled() -> bool {
    std::process::Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "RemoteDeck",
        ])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(not(target_os = "windows"))]
fn is_autostart_enabled() -> bool {
    false
}

#[cfg(target_os = "windows")]
fn apply_autostart(enabled: bool) -> Result<(), String> {
    if enabled {
        let exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
        let quoted = format!("\"{}\"", exe.display());
        let status = std::process::Command::new("reg")
            .args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "RemoteDeck",
                "/t",
                "REG_SZ",
                "/d",
                &quoted,
                "/f",
            ])
            .status()
            .map_err(|e| format!("reg add failed: {e}"))?;
        if !status.success() {
            return Err("reg add returned non-zero status".into());
        }
        Ok(())
    } else {
        let _ = std::process::Command::new("reg")
            .args([
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "RemoteDeck",
                "/f",
            ])
            .status();
        Ok(())
    }
}

#[cfg(not(target_os = "windows"))]
fn apply_autostart(_enabled: bool) -> Result<(), String> {
    Err("only supported on Windows".into())
}

async fn get_autostart(ConnectInfo(addr): ConnectInfo<SocketAddr>) -> impl IntoResponse {
    if !addr.ip().is_loopback() {
        return StatusCode::FORBIDDEN.into_response();
    }
    Json(AutostartState {
        enabled: is_autostart_enabled(),
    })
    .into_response()
}

async fn set_autostart_api(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(req): Json<AutostartState>,
) -> impl IntoResponse {
    if !addr.ip().is_loopback() {
        return (
            StatusCode::FORBIDDEN,
            Json(CommandResponse::err(
                "autostart updates allowed from host PC only",
            )),
        );
    }
    match apply_autostart(req.enabled) {
        Ok(()) => (StatusCode::OK, Json(CommandResponse::ok())),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(CommandResponse::err(e)),
        ),
    }
}

async fn discord_callback() -> Html<&'static str> {
    Html(
        "<!doctype html><html><body style='font-family:sans-serif;background:#0f1115;color:#eef1f5;padding:32px'><h2>Discord authorization received</h2><p>You can close this tab and return to RemoteDeck.</p></body></html>",
    )
}

async fn get_info(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(state): State<AppState>,
) -> Json<AppInfo> {
    let net_cfg = state.network.read().await.clone();
    let available_ips = list_lan_ips();
    let selected_ip = resolve_display_ip(&net_cfg, &available_ips);
    let scheme = "http";
    let base_url = format!("{scheme}://{selected_ip}:{}", state.bound_port);
    let remote_url = if addr.ip().is_loopback() {
        let token = state.auth_token.read().await;
        format!("{base_url}?token={token}")
    } else {
        base_url
    };
    let qr_svg = render_qr_svg(&remote_url);
    let bound_port = state.bound_port;
    let (firewall_ok, firewall_note) = if addr.ip().is_loopback() {
        tokio::task::spawn_blocking(move || check_firewall_status(bound_port))
            .await
            .unwrap_or((false, "Firewall check failed.".into()))
    } else {
        (true, String::new())
    };
    Json(AppInfo {
        app_name: "RemoteDeck",
        version: env!("CARGO_PKG_VERSION"),
        pid: std::process::id(),
        port: net_cfg.port,
        bound_port,
        selected_ip,
        available_ips,
        firewall_ok,
        firewall_note,
        remote_url,
        editor_url: state.editor_url.clone(),
        layout_path: state.layout_path.display().to_string(),
        qr_svg,
    })
}

async fn get_discord_config(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if !addr.ip().is_loopback() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let cfg = DiscordConfig::load(&state.discord_path);
    Json(DiscordConfigPublic {
        configured: cfg.is_configured(),
        client_id: cfg.client_id,
        redirect_uri: cfg.redirect_uri,
    })
    .into_response()
}

async fn save_discord_config(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(state): State<AppState>,
    Json(req): Json<DiscordConfigUpdate>,
) -> impl IntoResponse {
    if !addr.ip().is_loopback() {
        return (
            StatusCode::FORBIDDEN,
            Json(CommandResponse::err(
                "discord config updates allowed from host PC only",
            )),
        );
    }
    let client_id = req.client_id.trim().to_string();
    if client_id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(CommandResponse::err("client_id cannot be empty")),
        );
    }
    let mut cfg = DiscordConfig::load(&state.discord_path);
    let secret = req.client_secret.trim();
    if !secret.is_empty() && secret != cfg.client_secret {
        cfg.client_secret = secret.to_string();
        cfg.access_token = None;
    }
    cfg.client_id = client_id;
    if !cfg.is_configured() {
        return (
            StatusCode::BAD_REQUEST,
            Json(CommandResponse::err(
                "client_secret is required on first setup",
            )),
        );
    }
    match cfg.save(&state.discord_path) {
        Ok(()) => (StatusCode::OK, Json(CommandResponse::ok())),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(CommandResponse::err(e)),
        ),
    }
}

async fn update_network(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(state): State<AppState>,
    Json(req): Json<NetworkUpdateRequest>,
) -> impl IntoResponse {
    if !addr.ip().is_loopback() {
        return (
            StatusCode::FORBIDDEN,
            Json(NetworkUpdateResponse {
                ok: false,
                restart_required: false,
                error: Some("network updates allowed from host PC only".into()),
            }),
        );
    }
    if req.port < 1024 {
        return (
            StatusCode::BAD_REQUEST,
            Json(NetworkUpdateResponse {
                ok: false,
                restart_required: false,
                error: Some("port must be between 1024 and 65535".into()),
            }),
        );
    }
    let clean_ip = req
        .selected_ip
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ip) = clean_ip.as_deref()
        && ip.parse::<Ipv4Addr>().is_err()
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(NetworkUpdateResponse {
                ok: false,
                restart_required: false,
                error: Some(format!("invalid IPv4 address: {ip}")),
            }),
        );
    }
    let next = NetworkConfig {
        port: req.port,
        selected_ip: clean_ip,
    };
    if let Err(e) = save_network_config(&state.network_path, &next) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(NetworkUpdateResponse {
                ok: false,
                restart_required: false,
                error: Some(e),
            }),
        );
    }
    let restart_required = next.port != state.bound_port;
    *state.network.write().await = next;
    (
        StatusCode::OK,
        Json(NetworkUpdateResponse {
            ok: true,
            restart_required,
            error: None,
        }),
    )
}

async fn regenerate_auth(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if !addr.ip().is_loopback() {
        return (
            StatusCode::FORBIDDEN,
            Json(CommandResponse::err(
                "token regeneration allowed from host PC only",
            )),
        );
    }
    let next = generate_token();
    if let Err(e) = save_token(&state.auth_path, &next) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(CommandResponse::err(e)),
        );
    }
    *state.auth_token.write().await = next;
    let _ = state.tx.send(r#"{"event":"auth_rotated"}"#.into());
    (StatusCode::OK, Json(CommandResponse::ok()))
}

fn render_qr_svg(data: &str) -> Option<String> {
    let qr = qr2term::qr::Qr::from(data).ok()?;
    let matrix = qr.to_matrix();
    let size = matrix.size();
    let quiet = 2usize;
    let total = size + quiet * 2;
    let mut path = String::new();
    for (i, px) in matrix.pixels().iter().enumerate() {
        if format!("{px:?}") == "Dark" {
            let x = (i % size) + quiet;
            let y = (i / size) + quiet;
            path.push_str(&format!("M{x},{y}h1v1h-1z"));
        }
    }
    Some(format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {total} {total}' shape-rendering='crispEdges' role='img' aria-label='QR code for RemoteDeck phone connection'><rect width='{total}' height='{total}' fill='#ffffff'/><path d='{path}' fill='#0c0f14'/></svg>"
    ))
}

async fn get_discord(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Query(query): Query<AuthQuery>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if !is_authorized(addr, &query, &state).await {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(state.discord.state.read().await.clone()).into_response()
}

async fn get_media(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Query(query): Query<AuthQuery>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if !is_authorized(addr, &query, &state).await {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(state.media.state.read().await.clone()).into_response()
}

async fn get_media_art(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Query(query): Query<AuthQuery>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if !is_authorized(addr, &query, &state).await {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let guard = state.media.art.read().await;
    match guard.as_ref() {
        Some((ct, bytes)) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, ct.clone()),
                (header::CACHE_CONTROL, "no-store".to_string()),
            ],
            bytes.clone(),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn get_windows(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Query(query): Query<AuthQuery>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if !is_authorized(addr, &query, &state).await {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(state.windows.state.read().await.clone()).into_response()
}

async fn get_window_icon(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Query(query): Query<AuthQuery>,
    AxumPath(hwnd): AxumPath<u64>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if !is_authorized(addr, &query, &state).await {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match crate::windows_list::get_window_icon_bmp(hwnd) {
        Some(bmp) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/bmp"),
                (header::CACHE_CONTROL, "public, max-age=30"),
            ],
            bmp,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn get_layout(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Query(query): Query<AuthQuery>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if !is_authorized(addr, &query, &state).await {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(state.layout.read().await.clone()).into_response()
}

async fn put_layout(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(state): State<AppState>,
    Json(next): Json<LayoutConfig>,
) -> impl IntoResponse {
    if !addr.ip().is_loopback() {
        return (
            StatusCode::FORBIDDEN,
            Json(CommandResponse::err(
                "editor updates allowed from host PC only",
            )),
        );
    }
    if let Err(e) = save_layout(&state.layout_path, &next) {
        return (StatusCode::BAD_REQUEST, Json(CommandResponse::err(e)));
    }
    *state.layout.write().await = next;
    let _ = state.tx.send(r#"{"event":"layout_updated"}"#.into());
    (StatusCode::OK, Json(CommandResponse::ok()))
}

async fn ws_handler(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Query(query): Query<AuthQuery>,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if !is_authorized(addr, &query, &state).await {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let is_loopback = addr.ip().is_loopback();
    ws.on_upgrade(move |socket| handle_socket(socket, state, is_loopback))
        .into_response()
}

async fn handle_socket(mut socket: WebSocket, state: AppState, is_loopback: bool) {
    let mut rx = state.tx.subscribe();
    loop {
        tokio::select! {
            incoming = socket.recv() => {
                let Some(Ok(msg)) = incoming else {
                    break;
                };
                let Message::Text(text) = msg else {
                    continue;
                };
                let resp = match parse_command(&text) {
                    Ok(cmd) => match cmd.action.as_str() {
                        "discord_toggle_mute" => match state.discord.toggle_mute().await {
                            Ok(()) => CommandResponse::ok(),
                            Err(e) => CommandResponse::err(e),
                        },
                        "discord_toggle_deafen" => match state.discord.toggle_deafen().await {
                            Ok(()) => CommandResponse::ok(),
                            Err(e) => CommandResponse::err(e),
                        },
                        "sequence" => {
                            let parsed = match cmd.payload.as_deref() {
                                Some(payload) => validate_sequence(payload),
                                None => Err("missing sequence payload".to_string()),
                            };
                            match parsed {
                                Ok(steps) => {
                                    let discord = state.discord.clone();
                                    tokio::spawn(async move {
                                        for step in steps {
                                            match step.action.as_str() {
                                                "discord_toggle_mute" => { let _ = discord.toggle_mute().await; }
                                                "discord_toggle_deafen" => { let _ = discord.toggle_deafen().await; }
                                                other => { let _ = actions::execute_command(other, step.payload.as_deref()); }
                                            }
                                            if step.delay_ms > 0 {
                                                tokio::time::sleep(Duration::from_millis(step.delay_ms)).await;
                                            }
                                        }
                                    });
                                    CommandResponse::ok()
                                }
                                Err(e) => CommandResponse::err(e),
                            }
                        }
                        other => match actions::execute_command(other, cmd.payload.as_deref()) {
                            Ok(()) => CommandResponse::ok(),
                            Err(e) => CommandResponse::err(e),
                        },
                    },
                    Err(e) => CommandResponse::err(e),
                };
                let payload = serde_json::to_string(&resp)
                    .unwrap_or_else(|_| r#"{"ok":false,"error":"serialize failed"}"#.into());
                if socket.send(Message::Text(payload.into())).await.is_err() {
                    break;
                }
            }
            event = rx.recv() => {
                if let Ok(text) = event {
                    // Audit fix: disconnect existing LAN clients immediately when pairing token rotates.
                    if !is_loopback && text == r#"{"event":"auth_rotated"}"# {
                        let _ = socket.send(Message::Close(None)).await;
                        break;
                    }
                    if socket.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_has_expected_length_and_hex() {
        let t = generate_token();
        assert_eq!(t.len(), 32);
        assert!(t.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn constant_time_compare_works() {
        assert!(constant_time_eq(b"abc123", b"abc123"));
        assert!(!constant_time_eq(b"abc123", b"abc124"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
    }

    #[test]
    fn network_config_defaults_to_8080() {
        let cfg = NetworkConfig::default();
        assert_eq!(cfg.port, DEFAULT_PORT);
        assert!(cfg.selected_ip.is_none());
    }

    #[test]
    fn stale_selected_ip_falls_back() {
        let cfg = NetworkConfig {
            port: 8080,
            selected_ip: Some("10.255.255.99".into()),
        };
        let available = vec!["192.168.1.10".to_string()];
        assert_ne!(resolve_display_ip(&cfg, &available), "10.255.255.99");
    }

    #[test]
    fn qr_svg_contains_path() {
        let svg = render_qr_svg("127.0.0.1:8080").expect("qr svg");
        assert!(svg.contains("<path d='M"));
    }
}
