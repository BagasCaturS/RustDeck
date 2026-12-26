use std::{
    collections::{HashMap, HashSet, hash_map::RandomState},
    fs,
    hash::{BuildHasher, Hasher},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json, Router,
    extract::{
        ConnectInfo, Path as AxumPath, Query, Request, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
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

static NEXT_CLIENT_ID: AtomicU64 = AtomicU64::new(1);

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
    pub clients: Arc<Mutex<HashMap<u64, ClientInfo>>>,
    pub revoked: Arc<Mutex<HashSet<String>>>,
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

#[derive(Debug, Clone, Serialize)]
pub struct ClientInfo {
    pub id: u64,
    pub ip: String,
    pub label: String,
    pub connected_at: u64,
}

fn client_revoked_event(id: u64) -> String {
    format!(r#"{{"event":"client_revoked","id":{id}}}"#)
}

// shortcut: blocks exact IP + User-Agent until token rotation or restart, upgrade to per-device tokens for strong pairing
fn client_key(ip: &str, label: &str) -> String {
    format!("{ip}\n{label}")
}

fn origin_matches_host(origin: &str, host: &str) -> bool {
    let Some((scheme, rest)) = origin.trim().split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let authority = rest.trim_end_matches('/');
    !authority.is_empty() && authority.eq_ignore_ascii_case(host.trim())
}

fn host_is_loopback(host: &str) -> bool {
    let host = host.trim();
    let name = if let Some(rest) = host.strip_prefix('[') {
        match rest.split_once(']') {
            Some((inside, _)) => format!("[{}]", inside.to_ascii_lowercase()),
            None => return false,
        }
    } else {
        host.split(':').next().unwrap_or("").to_ascii_lowercase()
    };
    matches!(name.as_str(), "localhost" | "127.0.0.1" | "[::1]")
}

fn request_allowed(peer_loopback: bool, host: Option<&str>, origin: Option<&str>) -> bool {
    if let Some(origin) = origin {
        let Some(host) = host else {
            return false;
        };
        if !origin_matches_host(origin, host) {
            return false;
        }
    }
    if peer_loopback
        && let Some(host) = host
        && !host_is_loopback(host)
    {
        return false;
    }
    true
}

fn token_authorized(addr: SocketAddr, provided: Option<&str>, expected: &str) -> bool {
    if addr.ip().is_loopback() {
        return true;
    }
    constant_time_eq(provided.unwrap_or("").as_bytes(), expected.as_bytes())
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
    let expected = state.auth_token.read().await;
    token_authorized(addr, query.token.as_deref(), expected.as_str())
}

async fn request_guard(req: Request, next: Next) -> Response {
    let peer_loopback = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip().is_loopback())
        .unwrap_or(false);
    let host = match req.headers().get(header::HOST) {
        Some(value) => match value.to_str() {
            Ok(text) => Some(text),
            Err(_) => return rejected_request(),
        },
        None => None,
    };
    let origin = match req.headers().get(header::ORIGIN) {
        Some(value) => match value.to_str() {
            Ok(text) => Some(text),
            Err(_) => return rejected_request(),
        },
        None => None,
    };
    if !request_allowed(peer_loopback, host, origin) {
        return rejected_request();
    }
    next.run(req).await
}

fn rejected_request() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(CommandResponse::err(
            "request rejected: invalid origin or host",
        )),
    )
        .into_response()
}

// shortcut: parses English netsh LocalPort output, upgrade to the Windows Firewall COM API if localized output matters
#[cfg(target_os = "windows")]
fn firewall_output_allows_port(output: &str, port: u16) -> bool {
    output.lines().any(|line| {
        let Some((key, value)) = line.split_once(':') else {
            return false;
        };
        key.trim().eq_ignore_ascii_case("localport") && local_port_value_allows(value, port)
    })
}

#[cfg(target_os = "windows")]
fn local_port_value_allows(value: &str, port: u16) -> bool {
    let value = value.trim();
    if value.eq_ignore_ascii_case("any") {
        return true;
    }
    value.split(',').any(|part| {
        let part = part.trim();
        if let Some((start, end)) = part.split_once('-') {
            let (Ok(start), Ok(end)) = (start.trim().parse::<u16>(), end.trim().parse::<u16>())
            else {
                return false;
            };
            start <= port && port <= end
        } else {
            part.parse::<u16>() == Ok(port)
        }
    })
}

#[cfg(target_os = "windows")]
fn check_firewall_status(port: u16) -> (bool, String) {
    let out = crate::actions::hidden_command("netsh")
        .args(["advfirewall", "firewall", "show", "rule", "name=RemoteDeck"])
        .output();
    match out {
        Ok(o)
            if o.status.success()
                && firewall_output_allows_port(&String::from_utf8_lossy(&o.stdout), port) =>
        {
            (true, "Firewall rule found for RemoteDeck.".into())
        }
        _ => (
            false,
            format!(
                "No inbound RemoteDeck rule allows TCP port {port}. If your phone cannot connect, run in Admin PowerShell: New-NetFirewallRule -DisplayName \"RemoteDeck\" -Direction Inbound -Action Allow -Protocol TCP -LocalPort {port} -Profile Private"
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
        .route("/api/devices", get(get_devices))
        .route("/api/devices/{id}/revoke", post(revoke_device))
        .route("/api/auth/regenerate", post(regenerate_auth))
        .route("/api/network", post(update_network))
        .route("/api/discord", get(get_discord))
        .route("/api/discord/authorize", post(discord_authorize))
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
        .layer(middleware::from_fn(request_guard))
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
    crate::actions::hidden_command("reg")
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
        let status = crate::actions::hidden_command("reg")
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
        let _ = crate::actions::hidden_command("reg")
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

async fn discord_authorize(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if !addr.ip().is_loopback() {
        return (
            StatusCode::FORBIDDEN,
            Json(CommandResponse::err(
                "discord authorization allowed from host PC only",
            )),
        );
    }
    match state.discord.request_reauth().await {
        Ok(()) => (StatusCode::OK, Json(CommandResponse::ok())),
        Err(e) => (StatusCode::BAD_REQUEST, Json(CommandResponse::err(e))),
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

async fn get_devices(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if !addr.ip().is_loopback() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut devices: Vec<ClientInfo> = state
        .clients
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .cloned()
        .collect();
    devices.sort_by_key(|d| d.id);
    Json(devices).into_response()
}

async fn revoke_device(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<u64>,
) -> impl IntoResponse {
    if !addr.ip().is_loopback() {
        return (
            StatusCode::FORBIDDEN,
            Json(CommandResponse::err(
                "device revocation allowed from host PC only",
            )),
        );
    }
    let removed = state
        .clients
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&id);
    let Some(info) = removed else {
        return (
            StatusCode::NOT_FOUND,
            Json(CommandResponse::err("device not connected")),
        );
    };
    state
        .revoked
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(client_key(&info.ip, &info.label));
    let _ = state.tx.send(client_revoked_event(id));
    (StatusCode::OK, Json(CommandResponse::ok()))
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
    state
        .revoked
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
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
    headers: axum::http::HeaderMap,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if !is_authorized(addr, &query, &state).await {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let is_loopback = addr.ip().is_loopback();
    let ip = addr.ip().to_string();
    let label = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().chars().take(120).collect::<String>())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown device".into());
    if state
        .revoked
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&client_key(&ip, &label))
    {
        return (
            StatusCode::FORBIDDEN,
            Json(CommandResponse::err("device has been revoked")),
        )
            .into_response();
    }
    ws.on_upgrade(move |socket| handle_socket(socket, state, is_loopback, ip, label))
        .into_response()
}

async fn handle_socket(
    mut socket: WebSocket,
    state: AppState,
    is_loopback: bool,
    ip: String,
    label: String,
) {
    let mut rx = state.tx.subscribe();
    let client_id = NEXT_CLIENT_ID.fetch_add(1, Ordering::Relaxed);
    let connected_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    state
        .clients
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(
            client_id,
            ClientInfo {
                id: client_id,
                ip,
                label,
                connected_at,
            },
        );
    let revoke_event = client_revoked_event(client_id);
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
                match event {
                    Ok(text) => {
                        // Audit fix: disconnect existing LAN clients immediately when pairing token rotates.
                        if !is_loopback && text == r#"{"event":"auth_rotated"}"# {
                            let _ = socket.send(Message::Close(None)).await;
                            break;
                        }
                        if text == revoke_event {
                            let _ = socket.send(Message::Close(None)).await;
                            break;
                        }
                        if socket.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let _ = socket.send(Message::Close(None)).await;
                        break;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
    state
        .clients
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&client_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{media::MediaState, windows_list::WindowsState};

    fn test_state() -> AppState {
        let (tx, _) = broadcast::channel::<String>(8);
        AppState {
            layout: Arc::new(RwLock::new(LayoutConfig::default())),
            layout_path: PathBuf::from("test-layout.json"),
            auth_token: Arc::new(RwLock::new("secret-token".into())),
            auth_path: PathBuf::from("test-auth.json"),
            clients: Arc::new(Mutex::new(HashMap::new())),
            revoked: Arc::new(Mutex::new(HashSet::new())),
            discord_path: PathBuf::from("test-discord.json"),
            network: Arc::new(RwLock::new(NetworkConfig::default())),
            network_path: PathBuf::from("test-network.json"),
            bound_port: 8080,
            editor_url: "http://127.0.0.1:8080/editor".into(),
            tx,
            discord: DiscordHandle::test_handle(),
            media: MediaHandle {
                state: Arc::new(RwLock::new(MediaState::default())),
                art: Arc::new(RwLock::new(None)),
            },
            windows: WindowsHandle {
                state: Arc::new(RwLock::new(WindowsState::default())),
            },
        }
    }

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

    #[test]
    fn client_revoked_event_has_expected_shape() {
        assert_eq!(
            client_revoked_event(42),
            r#"{"event":"client_revoked","id":42}"#
        );
    }

    #[test]
    fn request_guard_rejects_cross_origin_and_rebinding() {
        assert!(request_allowed(true, Some("127.0.0.1:8080"), None));
        assert!(request_allowed(true, Some("localhost:8080"), None));
        assert!(request_allowed(true, Some("[::1]:8080"), None));
        assert!(request_allowed(
            true,
            Some("127.0.0.1:8080"),
            Some("http://127.0.0.1:8080")
        ));
        assert!(!request_allowed(
            true,
            Some("127.0.0.1:8080"),
            Some("https://evil.example")
        ));
        assert!(!request_allowed(true, Some("evil.example:8080"), None));
        assert!(!request_allowed(true, Some("192.168.1.10:8080"), None));
        assert!(!request_allowed(true, Some("127.0.0.1:8080"), Some("null")));
        assert!(!request_allowed(true, None, Some("http://127.0.0.1:8080")));
        assert!(request_allowed(
            false,
            Some("192.168.1.10:8080"),
            Some("http://192.168.1.10:8080")
        ));
        assert!(!request_allowed(
            false,
            Some("192.168.1.10:8080"),
            Some("http://192.168.1.10:9000")
        ));
    }

    #[test]
    fn token_guard_requires_token_off_loopback() {
        let loopback = SocketAddr::from(([127, 0, 0, 1], 8080));
        let lan = SocketAddr::from(([192, 168, 1, 20], 8080));
        assert!(token_authorized(loopback, Some("wrong"), "secret"));
        assert!(token_authorized(lan, Some("secret"), "secret"));
        assert!(!token_authorized(lan, Some("wrong"), "secret"));
        assert!(!token_authorized(lan, None, "secret"));
    }

    #[tokio::test]
    async fn route_guards_enforce_token_and_loopback() {
        let state = test_state();
        let lan = SocketAddr::from(([192, 168, 1, 20], 8080));
        let loopback = SocketAddr::from(([127, 0, 0, 1], 8080));

        let res = get_layout(
            ConnectInfo(lan),
            Query(AuthQuery { token: None }),
            State(state.clone()),
        )
        .await
        .into_response();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        let res = get_layout(
            ConnectInfo(lan),
            Query(AuthQuery {
                token: Some("wrong".into()),
            }),
            State(state.clone()),
        )
        .await
        .into_response();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        let res = get_layout(
            ConnectInfo(lan),
            Query(AuthQuery {
                token: Some("secret-token".into()),
            }),
            State(state.clone()),
        )
        .await
        .into_response();
        assert_eq!(res.status(), StatusCode::OK);

        let res = get_media(
            ConnectInfo(loopback),
            Query(AuthQuery { token: None }),
            State(state.clone()),
        )
        .await
        .into_response();
        assert_eq!(res.status(), StatusCode::OK);

        let res = get_devices(ConnectInfo(lan), State(state.clone()))
            .await
            .into_response();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = discord_authorize(ConnectInfo(lan), State(state.clone()))
            .await
            .into_response();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        state.discord.state.write().await.configured = true;
        let res = discord_authorize(ConnectInfo(loopback), State(state.clone()))
            .await
            .into_response();
        assert_eq!(res.status(), StatusCode::OK);

        let res = regenerate_auth(ConnectInfo(lan), State(state))
            .await
            .into_response();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn revoked_device_block_matches_ip_and_label() {
        let mut set = HashSet::new();
        assert!(!set.contains(&client_key("192.168.1.5", "Phone")));
        set.insert(client_key("192.168.1.5", "Phone"));
        assert!(set.contains(&client_key("192.168.1.5", "Phone")));
        assert!(!set.contains(&client_key("192.168.1.6", "Phone")));
        assert!(!set.contains(&client_key("192.168.1.5", "Tablet")));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn firewall_rule_requires_matching_port() {
        let output = "Rule Name: RemoteDeck\nLocalPort: 9000\n";
        assert!(firewall_output_allows_port(output, 9000));
        assert!(!firewall_output_allows_port(output, 8080));
        assert!(firewall_output_allows_port("LocalPort: Any\n", 8080));
        assert!(firewall_output_allows_port("LocalPort: 8000-9000\n", 8080));
        assert!(!firewall_output_allows_port("Rule Name: Other\n", 8080));
    }
}
