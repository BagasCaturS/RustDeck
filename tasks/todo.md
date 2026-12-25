# Plan: RemoteDeck — Full Feature Roadmap (Ordered by Urgency)

**Goal:** Stabilize the new native desktop GUI build, lock down LAN access, and roll out discovered features in strict urgency order from P0 (critical/foundation) to P3 (nice-to-have integrations).
**Acceptance criteria:**
- [ ] Current native GUI (`tao` + `wry` + `assets/icon.ico`) builds and launches with no terminal window.
- [ ] LAN control routes (`/ws`, sensitive actions) require pairing token auth while loopback stays usable.
- [ ] Each implemented slice passes its `Verify:` check and checkpoint before moving forward.
**Out of scope:** Cloud relay/internet hosting, plugin marketplace/SDK, native Android/iOS APK, LLM/AI chat triggers.
**Commands:** test `cargo test` | lint `cargo clippy --all-targets -- -D warnings` | build `cargo build --release`
**Assumptions:** Solo Windows 10/11 user on private home Wi-Fi; keep existing Rust `axum` + `tao`/`wry` stack; ask before adding new dependencies.

---

## Existing Progress (Preserved from Prototype 3 & Native GUI)
- [x] Discord Task 1: `.gitignore` & `src/discord_config.rs` (Checkpoint 1 passed)
- [x] Discord Task 2: `src/discord_ipc.rs` binary framing + unit tests (Checkpoint 1 passed)
- [x] Discord Task 3: `src/discord_ipc.rs` Windows named pipe helper (Checkpoint 1 passed)
- [x] Discord Task 7: `WidgetKind::Discord` in `src/layout.rs` + `/editor` & remote display rendering (UI done; awaiting local build check)
- [ ] (pending local build verify) GUI Wrapper: `tao` + `wry` windowless shell, `build.rs` + `assets/icon.ico`, `src/app_icon.rs`, `GET /api/info`, Connect Phone QR modal | files: `Cargo.toml`, `build.rs`, `src/main.rs`, `src/server.rs`, `src/app_icon.rs`, `src/editor.html` | Verify: `cargo build --release` -> launches `RemoteDeck.exe` with icon, zero console window, QR modal renders.
- [x] (code done, lowered from P0 — awaiting local build/test verify) P0.4 Pairing PIN / Session Token on `/ws` & `POST /api/auth/regenerate` (`auth.json` + QR `?token=...` + `localStorage` in `src/index.html` + unit tests) | files: `src/server.rs`, `src/main.rs`, `src/editor.html`, `src/index.html`
- [x] (code done, lowered from P0 — awaiting local build/test verify) P0.5 Single-Instance Lock (Win32 named mutex `Local\RemoteDeckSingleInstance` + focus existing window) | files: `src/main.rs`
- [x] (code done, lowered from P0 — awaiting local build/test verify) P0.6 `launch_app` denylist hardening + unit tests (`cmd`, `powershell`, `pwsh`, `wscript`, `cscript`, `mshta`, `regedit`, `format`, unsafe schemes) | files: `src/protocol.rs`
- [x] (code done, lowered from P0 — awaiting local build/test verify) P0.7 Custom Port & Bind Interface Selector (`network.json` + `list_lan_ips` + `POST /api/network` + UI in Connect Phone modal) | files: `src/main.rs`, `src/server.rs`, `src/editor.html`
- [x] (code done, lowered from P0 — awaiting local build/test verify) P0.8 Windows Firewall Check (`netsh` check on loopback `/api/info` + copyable rule hint in Connect Phone modal) | files: `src/server.rs`, `src/editor.html`
- [x] (code done, lowered from P1 — awaiting local build/phone verify) P1.1 PWA Manifest (`/manifest.json`, `/icon.svg`) + Screen Wake Lock API | files: `src/server.rs`, `src/index.html`
- [x] (code done, lowered from P1 — awaiting local build/phone verify) P1.2 Backoff Auto-Reconnect (`1s->5s`), click-to-retry status pill, auth failure hint | files: `src/index.html`
- [x] (code done, lowered from P1 — awaiting local build/phone verify) P1.3 Haptic feedback (`navigator.vibrate(15)`) + visual tap pulse (respects `prefers-reduced-motion`) | files: `src/index.html`

---

## P0 — Kritis (Wajib Duluan: Stabilisasi, Keamanan LAN & Aplikasi Desktop)
- [ ] P0.1 Verify Discord Task 4: `ureq` OAuth2 token exchange + `GET /discord/callback` | files: `src/discord.rs`, `src/server.rs`, `Cargo.toml` | Verify: `cargo test` passes & OAuth callback shows success page.
- [ ] P0.2 Verify Discord Task 5: Event subscriptions (`VOICE_SETTINGS_UPDATE`, `VOICE_CHANNEL_SELECT`, `NOTIFICATION_CREATE`) + broadcast `discord_state` | files: `src/discord.rs` | Verify: mute/deafen/notification updates appear live on remote display.
- [ ] P0.3 Verify Discord Task 6: `discord_toggle_mute` & `discord_toggle_deafen` WS actions | files: `src/server.rs`, `src/discord.rs` | Verify: tapping Discord buttons toggles real Discord voice state.
- [ ] **Checkpoint P0-A**: `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo build --release` pass; native GUI & Discord verified.
- [ ] **Checkpoint P0-B / P0-C**: `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo build --release` pass; all P0 security, single-instance, network, and firewall checks verified.

---

## P1 — Tinggi (Quick Wins & Produktivitas Harian)
- [ ] **Checkpoint P1-A**: `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo build --release` + mobile phone UX test pass (Add to Home Screen, Wake Lock, reconnect, tap pulse).
- [ ] **[NEXT URGENT]** P1.4 Album Art Endpoint (`GET /api/media/art` from cached SMTC thumbnail) | files: `src/media.rs`, `src/server.rs`, `src/index.html` | Verify: `MediaPlayer` displays real cover art and updates when track changes.
- [ ] P1.5 Exact Master Volume Readout & Direct Set (`0-100%`) + SMTC Media Seek/Scrubbing | files: `src/media.rs`, `src/actions.rs`, `src/server.rs`, `src/index.html` | Verify: slider reflects actual Windows volume and seeks media timeline.
- [ ] P1.6 Extended Power Controls (Sleep, Restart, Shutdown, Sign Out, Turn Off Monitor — all hold-to-confirm) | files: `src/actions.rs`, `src/layout.rs`, `src/index.html`, `src/editor.html` | Verify: quick tap does not fire; hold triggers action cleanly.
- [ ] **Checkpoint P1-B**: `cargo test`, `cargo clippy`, `cargo build --release` pass; media & power verified.
- [ ] P1.7 Multi-Action Sequences / Macros (`WidgetKind::Sequence` with step list + delay, capped at 10 steps) | files: `src/layout.rs`, `src/actions.rs`, `src/editor.html` | Verify: unit test validates step limits; single tap runs sequence in order.
- [ ] P1.8 Auto-Switch Page by Active App (hook into `src/windows_list.rs` active `hwnd`) | files: `src/windows_list.rs`, `src/layout.rs`, `src/index.html`, `src/editor.html` | Verify: focusing mapped app switches remote display page automatically.
- [ ] P1.9 Extended Hotkey Keys (`backspace`, `delete`, `home`, `end`, `pgup`, `pgdn`, `numpad`) & `type_text` | files: `src/protocol.rs`, `src/actions.rs` | Verify: `cargo test` parses all new keys and `type_text` outputs Unicode string.
- [ ] **Checkpoint P1-C**: `cargo test`, `cargo clippy`, `cargo build --release` pass.
- [ ] P1.10 In-App Discord Setup Wizard (configure `client_id`/`client_secret` + OAuth link in GUI, no manual JSON edit) | files: `src/discord_config.rs`, `src/server.rs`, `src/editor.html` | Verify: saving credentials works loopback-only without exposing secrets on LAN.
- [ ] P1.11 Multiple Profiles & Import / Export Layout JSON | files: `src/layout.rs`, `src/server.rs`, `src/editor.html` | Verify: export downloads valid `.json`, import validates and restores profile cleanly.
- [ ] P1.12 Undo / Redo Stack (`Ctrl+Z` / `Ctrl+Y`) in `/editor` | files: `src/editor.html` | Verify: move/resize/delete/edit reverts and reapplies cleanly without losing state.
- [ ] P1.13 Drag-to-Reorder Pages & Duplicate Widget / Page in `/editor` | files: `src/editor.html` | Verify: reordered pages persist across save and reload.
- [ ] **Checkpoint P1-D**: full tests + build pass; editor workflow verified end-to-end.

---

## P2 — Menengah (Kontrol Audio, Monitoring Sistem & Kenyamanan Shell)
- [ ] P2.1 System Tray Icon & Minimize-to-Tray (Open, Copy URL, Quit) | files: `src/main.rs`, `Cargo.toml` (ask before adding `tray-icon` or use Win32 `Shell_NotifyIconW`) | Verify: closing window hides to tray and phone stays connected.
- [ ] P2.2 Start with Windows Toggle (Startup shortcut / Run key setting) | files: `src/main.rs`, `src/editor.html` | Verify: toggling creates/removes entry cleanly.
- [ ] P2.3 Paired Devices List & One-Click Revoke | files: `src/server.rs`, `src/editor.html` | Verify: active WS clients listed and disconnect immediately on revoke.
- [ ] P2.4 View-Only vs. Control Mode Per Device (separate QR/token scope) | files: `src/server.rs`, `src/index.html` | Verify: view-only client receives state updates but commands return 403/error.
- [ ] **Checkpoint P2-A**: tray, startup, and multi-device auth verified.
- [ ] P2.5 Per-App Volume Mixer (Windows Core Audio / WASAPI faders) | files: new `src/audio.rs`, `src/server.rs`, `src/layout.rs`, `src/index.html` | Verify: per-app faders adjust target app volume independently.
- [ ] P2.6 Audio Output Device Switcher (Headphones / Speakers / HDMI) | files: `src/audio.rs`, `src/actions.rs`, `src/editor.html` | Verify: one tap switches Windows default playback endpoint.
- [ ] P2.7 System Microphone Hardware Mute & Push-to-Talk | files: `src/audio.rs`, `src/actions.rs`, `src/index.html` | Verify: mic state reflects hardware mute independent of Discord.
- [ ] **Checkpoint P2-B**: `cargo test`, `cargo clippy`, `cargo build --release` pass; audio endpoints verified.
- [ ] P2.8 PC Stats Widget (CPU / RAM / GPU / Disk / Network live sparklines) | files: new `src/sysinfo.rs`, `src/server.rs`, `src/layout.rs`, `src/index.html` | Verify: stats update over `/ws` with low CPU overhead.
- [ ] P2.9 Saved Window Layouts / Snap Presets (Coding / Meeting / Gaming split layouts) | files: `src/windows_list.rs`, `src/actions.rs`, `src/editor.html` | Verify: preset moves/resizes matched windows to target bounds.
- [ ] P2.10 Keep-Awake / Caffeine Toggle (`SetThreadExecutionState`) | files: `src/actions.rs`, `src/layout.rs`, `src/index.html` | Verify: toggle prevents sleep and displays active state.
- [ ] **Checkpoint P2-C**: system monitoring and window management verified.
- [ ] P2.11 Toggle / Stateful Buttons synced to live PC state | files: `src/layout.rs`, `src/index.html`, `src/editor.html` | Verify: mute/Discord/caffeine tiles reflect real state changes in real time.
- [ ] P2.12 Folders / Sub-Pages (nested widget group inside a tile) | files: `src/layout.rs`, `src/index.html`, `src/editor.html` | Verify: tapping folder opens sub-grid with back button.
- [ ] P2.13 Long-Press / Double-Tap Secondary Action on a single tile | files: `src/layout.rs`, `src/index.html`, `src/editor.html` | Verify: tap fires primary action, hold fires secondary action.
- [ ] P2.14 Clipboard Quick Actions (paste snippets / send phone text to PC clipboard) | files: `src/actions.rs`, `src/server.rs`, `src/index.html` | Verify: snippet pastes into focused window; phone text appears in PC clipboard.
- [ ] P2.15 Script / Shell Command Runner (PowerShell/CMD hidden window + exit code) | files: `src/actions.rs`, `src/layout.rs`, `src/editor.html` | Verify: test script runs hidden and returns ok/error status.
- [ ] P2.16 Live Interactive Preview Mode in `/editor` | files: `src/editor.html` | Verify: preview simulates phone aspect ratio and fires commands.
- [ ] P2.17 Theme Customization & Custom SVG/PNG Icon Upload (`%APPDATA%\RemoteDeck\icons`) | files: `src/server.rs`, `src/editor.html`, `src/index.html` | Verify: uploaded icon renders in both `/editor` and remote display.
- [ ] **Checkpoint P2-D**: full regression test + `cargo build --release` pass.

---

## P3 — Rendah (Integrasi Eksternal & Polish Tambahan)
- [ ] P3.1 OBS Studio WebSocket v5 Integration (scenes, stream/record, audio mute) | files: new `src/obs.rs`, `src/server.rs`, `src/layout.rs` | Verify: scene switch & record toggle sync with OBS state.
- [ ] P3.2 Spotify / Media Source Direct Controls (shuffle, repeat, like-track) | files: `src/media.rs`, `src/actions.rs` | Verify: actions trigger cleanly on active media session.
- [ ] P3.3 Home Assistant / Smart Light Toggle (local REST call) | files: `src/actions.rs`, `src/editor.html` | Verify: tile toggles target entity and reports HTTP status.
- [ ] P3.4 Monitor Brightness Control (DDC/CI external / WMI laptop) | files: new `src/display.rs`, `src/actions.rs` | Verify: slider adjusts target display brightness.
- [ ] P3.5 Display Orientation / Screenshot Trigger / Night Light Toggle | files: `src/actions.rs` | Verify: screenshot saves/opens cleanly; toggle updates state.
- [ ] P3.6 Soundboard / Local Audio Clip Player (`.wav`/`.mp3`) | files: `src/actions.rs`, `src/editor.html` | Verify: tapping tile plays configured audio clip on PC output.
- [ ] P3.7 Scheduled / Timed Automations (profile switch or macro at set time) | files: new `src/scheduler.rs`, `src/main.rs`, `src/editor.html` | Verify: scheduled trigger fires once at configured clock time.
- [ ] P3.8 Inbound Webhook API (`POST /api/trigger/{id}` for scripts/CI/Home Assistant) | files: `src/server.rs` | Verify: authenticated POST triggers widget action or banner notification.
- [ ] P3.9 Idle Dim / Minimal Clock Screensaver Mode on Desk Tablet | files: `src/index.html` | Verify: display dims to clock after idle timeout and wakes on tap.
- [ ] **Final Check**: all accepted criteria checked; `cargo test`, `cargo clippy --all-targets -- -D warnings`, and `cargo build --release` green.

---

## Open Questions / Blockers
- [ ] Confirm whether closing the `RemoteDeck` window should **minimize to tray** or **quit the server** (blocks: P2.1).
- [ ] Confirm whether you use **OBS Studio**, **Home Assistant**, or **multiple audio outputs** daily (could promote P3.1, P3.3, or P2.6 to P1).

## Out-of-scope notes
- `discord.json` intentionally never read or committed.
- Ask before adding any new crates (`tray-icon`, `sysinfo`, `tungstenite`/OBS, etc.) when starting those tasks.
