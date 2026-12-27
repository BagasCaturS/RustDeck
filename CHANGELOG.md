# Changelog

All notable changes to RemoteDeck are documented here. This project follows
[Semantic Versioning](https://semver.org/).

## [0.4.5] - 2026-12-26

### Fixed

- Stop requesting the `relationships.read` scope during Discord `AUTHORIZE`; Discord returns `invalid_scope` unless the application has Social SDK approval, which blocked all re-authorization. Authorization now requests only the valid RPC/voice scopes.
- Online friends remain disabled with a clear status message when the scope is unavailable; the re-authorize prompt loop stays single-shot.
- Discord notifications card now scrolls its list properly inside the widget with a styled thin scrollbar instead of overflowing the card.

## [0.4.4] - 2026-12-26

### Fixed

- Discord authorization is now single-shot per explicit request (and once on first startup) instead of retrying `AUTHORIZE` every 5 seconds when authorization fails or is rejected, so the Discord consent prompt no longer reappears repeatedly after authorizing.
- Authorization errors now stay visible instead of being cleared by the reconnect loop; missing `relationships.read` after a fresh authorization reports that Discord did not grant the scope rather than prompting to re-authorize.

## [0.4.3] - 2026-12-26

### Added

- Host Connect Phone modal now shows Discord status and an **Authorize Discord** / **Re-authorize Discord** button; the loopback-only `POST /api/discord/authorize` endpoint clears the cached token and re-runs Discord authorization with `relationships.read`.
- Discord online friends support (`GET_RELATIONSHIPS`, `RELATIONSHIP_UPDATE`, online-friend widget rendering) and modular Discord widget presets (hub, mic, deafen, status, voice, notifications, friends).

## [0.4.2] - 2026-12-26

### Fixed

- Discord mute and deafen controls now work reliably: request and validate voice OAuth scopes, avoid the Windows synchronous named-pipe read/write deadlock via a session command queue with `PeekNamedPipe`, apply `SET_VOICE_SETTINGS` responses and voice update events (`VOICE_SETTINGS_UPDATE` and `_2`), use unique RPC nonces, and surface RPC errors on the Discord card.

## [0.4.1] - 2026-12-26

### Fixed

- Discord Desktop IPC connection errors now distinguish a missing RPC pipe from an access-denied pipe and provide actionable restart/privilege guidance.

## [0.4.0] - 2026-12-26

### Added

- New generic `weather` widget (live Open-Meteo conditions by editable city name) and `stopwatch` widget.
- Expanded preset library with consolidated generic Timer, Clock, Weather, and Open Windows presets whose parameters are editable in the Inspector, plus additional app, system, editing, and link presets.
- New weather and utility SVG icons, weather card styling, and richer preset categories.
- Improved lyric parsing for word-level LRC tags, TTML lyrics, and base64-encoded lyric data.
- Visual polish for the remote PWA, including a frosted-glass background and refreshed card styling.

### Fixed

- Origin and Host validation now blocks cross-site localhost WebSocket hijacking, DNS rebinding, and loopback CSRF.
- Corrupt layout recovery keeps the good backup file intact; layout validation rejects duplicate page and widget IDs.
- Device revocation persists per IP + User-Agent until token rotation or restart; broadcast laggy sockets close instead of missing revoke/rotate events.
- Lyrics lookup runs off the media polling thread; malformed LRC timestamps cannot panic the media thread.
- Remote UI: volume pointer-cancel keeps the current level, media progress uses the local clock, and timers/stopwatches survive page switches and are cleaned up when removed.
- Editor: undo history records one step per resize/text edit, the Connect Phone modal scrolls at the minimum window size, invalid port input shows an error, and sequence validation rejects unknown actions.
- Windows helpers hide console flashes from `netsh`, `reg`, and `shutdown`; firewall status validates the configured port.
- Security docs clarify that the pairing token grants full control and command validation is a guardrail, not a sandbox.

### Changed

- Power-action validation and dispatch share one enum; test-only IPC helpers moved into tests and redundant dead-code attributes removed.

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
