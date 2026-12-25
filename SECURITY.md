# Security Policy

## Supported versions

Security fixes land on the latest release line (`0.3.x`) until a newer minor series supersedes it.

## Reporting a vulnerability

Please report security issues **privately** — do not open a public issue or discussion with exploit details.

- Preferred: use GitHub's **Security → Report a vulnerability** advisory form on this repository.
- Alternative: email `bagascatursantoso@gmail.com` with a clear description, reproduction steps, affected version, and impact.

Please give the maintainer a reasonable opportunity to investigate and ship a fix before disclosing publicly.

## Security model & known limitations

RemoteDeck is designed for a **trusted private LAN** and makes the following explicit choices:

- The embedded server uses **plain HTTP and WebSocket (no TLS)** bound to `0.0.0.0`. Anyone who can observe network traffic on the same network can see requests. Do not expose the port to the internet, public Wi-Fi, or untrusted networks.
- Loopback clients (`127.0.0.1` / `::1`) are trusted without a token. Remote LAN clients must present the pairing token from `auth.json` via `?token=…`; comparisons are constant-time.
- Mutating routes (`PUT /api/layout`, `POST /api/network`, `POST /api/autostart`, `POST /api/auth/regenerate`, `GET/POST /api/discord/config`) are restricted to loopback. `GET /api/info` is public for metadata, but only loopback requests receive the pairing token URL/QR.
- The pairing token is a bearer credential cached in the phone browser's `localStorage` until regenerated. Regenerating disconnects existing non-loopback WebSockets.
- Discord `client_secret` and cached OAuth tokens are stored in plaintext in `%APPDATA%\RemoteDeck\discord.json`. Protect that file and rotate the secret if it is exposed.
- Command inputs are validated: `open_url` is limited to `http`/`https`, `launch_app` blocks dangerous schemes and common shell/system binaries, `type_text` is limited to 512 characters, `power_action` uses a fixed allowlist, and layout/sequence payloads enforce strict size/step limits.

If you need remote access outside your private LAN, place RemoteDeck behind a trusted VPN or authenticated TLS reverse proxy instead of exposing it directly.
