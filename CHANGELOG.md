# Changelog

All notable changes to RemoteDeck are documented here. This project follows
[Semantic Versioning](https://semver.org/).

## [0.3.0] - 2026-12-25

First public release.

### Added

- Native Windows desktop shell with WebView2, single-instance lock, runtime-rendered app icon, system tray, and start-with-Windows toggle.
- Embedded Axum HTTP + WebSocket server with pairing token auth, loopback-only mutation routes, QR code pairing, custom port, and network adapter selection.
- Mobile-first PWA remote UI with wake lock, reconnect backoff, and haptic feedback.
- Bento-grid layout editor: pages, drag-and-drop presets, span resizing, inspector, undo/redo, import/export JSON, and live save & push.
- Widgets: media keys, now-playing player, master volume slider, SMTC album art, LRCLIB lyrics, hotkeys, text typing, URL/app launching, window switcher with live icons, auto page switching, clock, timer, power lock, Discord voice, and multi-step sequences.
- Windows power actions (`lock`, `sleep`, `monitor_off`, `sign_out`, `restart`, `shutdown`) and media seeking.
- Discord Desktop RPC integration with OAuth token exchange, mute/deafen, voice channel state, and live notifications.
- Security validation for commands, launch targets, URL schemes, and layout/sequence payloads.
- Open-source documentation, MIT license, CI and tag-based Windows release workflows.
