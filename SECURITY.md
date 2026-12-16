# Security

## Remote access in short

The desktop app can run a built-in HTTP + WebSocket server so a phone can control it.
A paired device can do everything you can do in the app: read chats, send prompts, approve
tool calls, and upload and download files. Treat a paired phone like a logged-in session.

- The server is **off by default**. When on, it listens on `0.0.0.0:8787` (configurable in
  `~/.config/my-agents/config.json`).
- Pairing uses a one-time code shown with the QR code. It expires after 3 minutes, and
  pairing attempts are limited to 10 per 5 minutes per IP address.
- Each paired device gets its own random bearer token, compared in constant time. You can
  unpair devices in the app settings.
- File browsing over the API is limited to your home directory.
- The optional Cloudflare quick tunnel gives the server a public HTTPS address. Anyone who
  learns it can reach the server, though without a token they get no further than pairing.
  The address is published to ntfy.sh only in encrypted form (ChaCha20-Poly1305) under a
  topic derived from your server's secret key.
- APNs keys (`.p8`) stay on your computer; the path is stored in the config, not the key.

Recommendations:

- Keep remote access off if you don't use it.
- Prefer Tailscale or a trusted LAN over the public tunnel when you can.
- Unpair lost or old devices right away.
- Never commit `~/.config/my-agents/config.json` or `.p8` keys anywhere.

## Reporting a vulnerability

Please report security problems privately through GitHub:
**Security → Report a vulnerability** on this repository. Don't open a public issue for
anything that could put users at risk.
