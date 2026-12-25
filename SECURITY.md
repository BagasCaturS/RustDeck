# Security Policy

## Supported versions

Security fixes land on the latest release line (`0.4.x`) until a newer minor series supersedes it.

## Reporting a vulnerability

Please report security issues **privately** — do not open a public issue or discussion with exploit details.

- Preferred: use GitHub's **Security → Report a vulnerability** advisory form on this repository.
- Alternative: email `bagascatursantoso@gmail.com` with a clear description, reproduction steps, affected version, and impact.

Please give the maintainer a reasonable opportunity to investigate and ship a fix before disclosing publicly.

## Security model & known limitations

RemoteDeck is designed for a **trusted private LAN** and makes the following explicit choices:

- The embedded server uses **plain HTTP and WebSocket (no TLS)** bound to `0.0.0.0`. Anyone who can observe network traffic on the same network can see requests. Do not expose the port to the internet, public Wi-Fi, or untrusted networks.
- Loopback (`127.0.0.1` / `::1`) is trusted only when the `Host` header is also loopback (`127.0.0.1`, `localhost`, or `[::1]`); cross-origin requests are rejected. Remote LAN clients must present the pairing token from `auth.json` via `?token=…`; comparisons are constant-time.
- Mutating routes (`PUT /api/layout`, `POST /api/network`, `POST /api/autostart`, `POST /api/auth/regenerate`, `POST /api/devices/{id}/revoke`, `GET/POST /api/discord/config`) are restricted to loopback. `GET /api/info` is public for metadata, but only loopback requests receive the pairing token URL/QR.
- The pairing token is a bearer credential cached in the phone browser's `localStorage` until regenerated. Regenerating disconnects existing non-loopback WebSockets and clears the revoked-device block list.
- Discord `client_secret` and cached OAuth tokens are stored in plaintext in `%APPDATA%\RemoteDeck\discord.json`. Protect that file and rotate the secret if it is exposed.
- Input checks are a **guardrail, not a sandbox**: `open_url` is limited to `http`/`https`, `launch_app` has a short denylist, `type_text` is limited to 512 characters, `power_action` uses a fixed allowlist, and layout/sequence payloads enforce strict size/step limits. A valid pairing token grants full control — hotkeys and typed text can open a shell — so pair only trusted browsers/devices on your private LAN.

If you need remote access outside your private LAN, place RemoteDeck behind a trusted VPN or authenticated TLS reverse proxy instead of exposing it directly.
