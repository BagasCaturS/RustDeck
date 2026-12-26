<div align="center">
  <img src="assets/icon.svg" alt="RemoteDeck icon" width="96" height="96">

  # RemoteDeck

  **Turn your phone into a customizable wireless control deck for your Windows PC.**

  [![CI](https://github.com/BagasCaturS/RustDeck/actions/workflows/ci.yml/badge.svg)](https://github.com/BagasCaturS/RustDeck/actions/workflows/ci.yml)
  [![Release](https://img.shields.io/github/v/release/BagasCaturS/RustDeck?include_prereleases)](https://github.com/BagasCaturS/RustDeck/releases)
  [![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
</div>

RemoteDeck is a native Windows desktop app written in Rust. It wraps a local web server and serves a mobile-first control deck to any phone on the same Wi-Fi network. Pick up your phone, scan a QR code, and control media playback, master volume, open windows, power state, hotkeys, app launches, and Discord voice — with a bento-grid layout you can design from your PC browser. No cloud, no accounts, no mobile app required.

## Features

- **Bento-grid remote UI** — drag-and-drop widget editor with pages, resizable spans, 70+ widget presets, undo/redo, and JSON import/export.
- **Media & lyrics** — live now-playing card via Windows SMTC, playback controls, seeking, album art, master volume slider, and synced/plain lyrics from [LRCLIB](https://lrclib.net).
- **Weather & timers** — live current conditions from Open-Meteo by city name, plus countdown timers and a stopwatch.
- **Window switcher** — list and focus open windows with live icons and titles; optionally auto-switch pages based on the active app.
- **Actions** — media keys, custom hotkey combos, text typing, URL/app launching, power controls (`lock`, `sleep`, `monitor_off`, `sign_out`, `restart`, `shutdown`), and multi-step sequences.
- **Discord integration** — Discord Desktop RPC over named pipe: voice mute/deafen toggles, selected voice channel, and notifications.
- **Native Windows shell** — WebView2 host window, system tray, single-instance lock, start-with-Windows toggle, custom port and network adapter selection, and a server-rendered pairing QR code.
- **PWA-friendly mobile UI** — installable manifest, wake lock, auto-reconnect with backoff, and haptic tap feedback.
- **Local-first** — everything runs on your PC. LAN requests are gated by a per-install pairing token; mutating routes only accept loopback connections.

## Screens and workflow

| Host PC (`/editor`) | Phone (same Wi-Fi) |
| --- | --- |
| Design pages and widgets in a 3-pane editor — add/duplicate/reorder pages, drag widgets, resize spans, tune payloads in the inspector, export/import layout JSON, then **Save & Push**. | Scan the QR code from **Connect Phone** or open the copied URL. The deck renders full-screen, reconnects automatically, and sends commands over WebSocket. |

The editor also shows firewall status, the selected network adapter, the port, an autostart toggle, and a **Regenerate Token** control.

## Requirements

- **Windows 10 or 11** (x64).
- **WebView2 Runtime** — preinstalled on current Windows 11; otherwise install from Microsoft.
- To build from source:
  - Rust **1.85+** (the project uses edition 2024).
  - Visual Studio **Build Tools** with the *Desktop development with C++* workload (MSVC linker).
- No Node.js/npm required — HTML is embedded at compile time.

## Quick start

### Download a release

1. Grab `RemoteDeck-<version>-windows-x64.zip` from [Releases](../../releases) and extract `RemoteDeck.exe`.
2. Run `RemoteDeck.exe`. Windows SmartScreen may warn because the binary is unsigned — choose **More info → Run anyway** if you trust the source (or build it yourself below).
3. The **Host Editor** opens at `http://127.0.0.1:8080/editor`.

### Build from source

```powershell
git clone https://github.com/BagasCaturS/RustDeck.git
cd RustDeck
cargo build --release --locked
.\target\release\RemoteDeck.exe
```

For development: `cargo run` (debug builds log the PID, editor URL, and layout path to the console).

## Using RemoteDeck

1. Make sure your phone and PC are on the **same private Wi-Fi network**.
2. On the PC, open **Connect Phone** in the editor.
3. Scan the QR code with your phone camera, or copy the URL (`http://<pc-ip>:<port>/?token=<token>`).
4. Optionally add the page to your home screen for a standalone app experience.
5. Customize pages and widgets in the editor, then press **Save & Push** to update connected phones live.

### Firewall

RemoteDeck checks whether an inbound firewall rule named `RemoteDeck` exists. If not, the Connect Phone dialog shows the rule to run in an **Administrator PowerShell**:

```powershell
New-NetFirewallRule -DisplayName "RemoteDeck" -Direction Inbound -Action Allow `
  -Protocol TCP -LocalPort 8080 -Profile Private
```

Change `-LocalPort` if you use a port other than `8080`.

### System tray

Closing the desktop window hides the app to the system tray so the phone deck keeps working. Tray menu:

- **Open RemoteDeck** — restore the editor window.
- **Copy Phone URL** — open the Connect Phone dialog with the pairing URL/QR ready.
- **Quit** — stop the server and exit.

## Widgets

| Kind | What it does | Payload |
| --- | --- | --- |
| `media` | Sends one media-key action | `play_pause`, `prev_track`, `next_track`, `volume_mute`, `volume_down`, `volume_up` |
| `media_player` | Now-playing card, art, progress, play/pause | optional placeholder text |
| `volume_slider` | Master volume slider (0–100%) | — |
| `lyrics` | Synced/plain lyrics for the current track | — |
| `hotkey` | Sends a key combo to the focused window | e.g. `ctrl+shift+m`, `alt+f4`, `ctrl+c` |
| `open_url` | Opens a URL in the default browser | `https://...` (http/https only) |
| `launch_app` | Launches an executable, path, `.lnk`, or URI | exe name, path, or URI |
| `window_switcher` | Lists open windows, tap to focus | — |
| `clock` | Local clock | — |
| `timer` | Countdown timer | minutes, e.g. `25` |
| `stopwatch` | Local stopwatch (start/pause/double-tap reset) | — |
| `weather` | Current weather via Open-Meteo (needs phone internet) | city name, e.g. `Jakarta` |
| `power_lock` | Locks the workstation | — |
| `discord` | Discord voice controls and notifications (mute/deafen) | — |
| `sequence` | Runs up to 10 steps with delays | JSON steps in layout JSON |

Layout limits: **1–12 pages**, up to **32 widgets per page**, `columns` and widget spans from **1–6**. Pages can set `auto_app` to auto-activate when the active window title contains that substring.

## Configuration

All runtime data lives in `%APPDATA%\RemoteDeck` (the app falls back to the executable directory if `APPDATA` is unset, and migrates legacy files from the working/exe directory on first run).

| File | Purpose |
| --- | --- |
| `layout.json` | Pages and widgets. Atomic writes plus `.json.bak` backup; corrupt files are preserved as `.json.corrupt.bak`. |
| `network.json` | `{ "port": 8080, "selected_ip": null }`. Port must be `1024–65535`; changing it requires a restart. |
| `auth.json` | Pairing token (32 hex chars). Sent in `?token=…` for LAN API/WebSocket requests. |
| `discord.json` | Discord OAuth `client_id`, `client_secret`, optional cached `access_token`, and `redirect_uri`. |

`discord.json`, `layout.json`, `auth.json`, and `network.json` are ignored by git in case the app writes them next to the executable.

### Discord setup

RemoteDeck talks to the **Discord Desktop** app over its local RPC pipe, so Discord must be running on the PC.

1. Create an application in the [Discord Developer Portal](https://discord.com/developers/applications).
2. Add redirect URI `http://127.0.0.1:8080/discord/callback` (match your configured port and `redirect_uri`).
3. Save the `client_id` and `client_secret` via the loopback-only API from the PC:

   ```powershell
   Invoke-RestMethod -Method Post -Uri http://127.0.0.1:8080/api/discord/config `
     -ContentType 'application/json' `
     -Body '{"client_id":"YOUR_ID","client_secret":"YOUR_SECRET"}'
   ```

   Or write `%APPDATA%\RemoteDeck\discord.json` directly using the same field names plus `"redirect_uri"`.

The first connection triggers Discord's OAuth authorize prompt for the `rpc` and `rpc.notifications.read` scopes. Tokens are cached in `discord.json`; the secret is never returned by the API.

## HTTP & WebSocket API

Full details live in the source, but the surface is small:

- **Pages / assets**: `GET /` (mobile UI), `GET /editor` (host editor), `/manifest.json`, `/icon.svg`, `/health`, `/discord/callback`.
- **Info**: `GET /api/info` — metadata for LAN callers; loopback requests also receive `remote_url` and `qr_svg`.
- **State**: `GET /api/layout`, `/api/media`, `/api/media/art`, `/api/windows`, `/api/window-icon/{hwnd}`, `/api/discord`.
- **Host-only mutations (loopback required)**: `PUT /api/layout`, `POST /api/network`, `POST /api/autostart`, `POST /api/auth/regenerate`, `POST /api/devices/{id}/revoke`, `POST /api/discord/authorize`, `GET/POST /api/discord/config`.
- **Realtime**: WebSocket `GET /ws?token=…`.

WebSocket commands are JSON `{ "action": "...", "payload": "..." }` with replies `{ "ok": true }` or `{ "ok": false, "error": "..." }`:

`play_pause`, `prev_track`, `next_track`, `volume_mute`, `volume_down`, `volume_up`, `hotkey`, `type_text`, `open_url`, `launch_app`, `focus_window`, `power_lock`, `power_action`, `set_volume`, `media_seek`, `discord_toggle_mute`, `discord_toggle_deafen`, `sequence`.

The server broadcasts `layout_updated`, `auth_rotated`, `discord_state`, `media_state`, and `windows_state` to connected clients. Regenerating the token disconnects non-loopback sockets immediately.

## Security

RemoteDeck is intended for a **trusted private LAN**:

- The server speaks **plain HTTP/WebSocket** (no TLS) on `0.0.0.0`. Do not expose the port to the internet or untrusted networks.
- Loopback (`127.0.0.1` / `::1`) is trusted. Requests with a mismatched `Origin` header or a non-loopback `Host` are rejected. Other clients must present the pairing token; token comparison is constant-time.
- Sensitive mutations (layout, network config, autostart, Discord credentials, token rotation, device revoke) are **loopback-only**.
- A valid pairing token grants **full control**. Input checks — `http`/`https` URLs only, a `launch_app` denylist, 512-character `type_text` limit, power-action allowlist, and non-nested sequences — are guardrails against mistakes, not a sandbox. A token holder can still open applications or use hotkeys/text input to run commands, so only pair trusted browsers.
- Discord credentials are stored in plaintext in `%APPDATA%\RemoteDeck\discord.json` — keep that file private and rotate the secret if it leaks.

Found a vulnerability? Please follow [SECURITY.md](SECURITY.md) and report it privately.

## Project layout

```text
src/
  main.rs            Desktop shell, single-instance lock, tray, server startup
  server.rs          Axum HTTP + WebSocket server and routes
  protocol.rs        Command parsing and security validation
  actions.rs         Windows input, media keys, launching, power actions
  layout.rs          Layout schema, validation, persistence, defaults
  media.rs           SMTC now-playing, album art, volume, LRCLIB lyrics
  windows_list.rs    Window enumeration, icons, focus handling
  discord*.rs        Discord RPC pipe, OAuth token exchange, state broadcast
  tray.rs            Win32 system tray integration
  index.html         Embedded mobile remote UI
  editor.html        Embedded host editor UI
  app_icon.rs        Runtime app icon renderer
build.rs             Windows resource metadata + icon embedding
assets/              Icon files
```

## Contributing

Contributions are welcome — see [CONTRIBUTING.md](CONTRIBUTING.md) for setup, checks, and guidelines. Current roadmap ideas live in [tasks/todo.md](tasks/todo.md).

## License

RemoteDeck is available under the [MIT License](LICENSE).
