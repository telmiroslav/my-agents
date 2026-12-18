# Security

## Remote access in short

The desktop app can run a built-in server so a phone can control it.
A paired device can do everything you can do in the app: read chats, send prompts, approve
tool calls, and upload and download files. Treat a paired phone like a logged-in session.

- The server is **off by default**. When on, it listens on `0.0.0.0:8787` (configurable in
  `~/.config/my-agents/config.json`).
- The phone picks the route by itself: directly to the computer's LAN address when both are
  on the same Wi-Fi, otherwise through the built-in Cloudflare quick tunnel. Both routes
  carry the same end-to-end encryption, so the route only affects speed.

### End-to-end encryption

Everything between the phone and the computer is encrypted with keys that only these two
devices have. Cloudflare, ntfy.sh, your ISP and anyone on the same Wi-Fi see encrypted bytes
only: not the chats, not the files, not even which API endpoints the phone calls.

- The computer has a long-term X25519 key. Its public half reaches the phone inside the QR
  code, through the camera and not over the network, so nobody on the way can swap it.
- The phone creates its own X25519 key when pairing. The private half never leaves the
  phone: it is stored in the Keychain for this device only, not synced to iCloud and not
  included in backups.
- Every connection starts with fresh ephemeral keys on both sides. The session keys come
  from four X25519 exchanges (ephemeral and long-term keys of both sides) through
  HKDF-SHA256. Only the paired phone can read the computer's reply, and only the real
  computer can produce it. Recorded traffic stays unreadable even if a long-term key leaks
  later.
- After the handshake every WebSocket message is ChaCha20-Poly1305 with a per-direction
  counter as the nonce. A tampered, replayed, reordered or dropped message closes the
  connection.
- The computer uses `x25519-dalek`, `chacha20poly1305`, `hkdf` and `sha2`, the iOS app uses
  CryptoKit. A shared test vector checks that both sides produce identical bytes.

### Pairing and access

- Pairing uses a one-time 12-character code shown with the QR code. It expires after
  3 minutes and travels only inside the encrypted channel. Pairing attempts are limited to
  10 per 5 minutes per address (behind the tunnel, the address Cloudflare reports).
- There are no access tokens. The computer recognizes a paired phone by its public key in
  every handshake. Unpairing a device in the app settings removes its key and closes its
  connections.
- The tunnel address is public: anyone who learns it can connect, but without a paired key
  the server answers only the health check and the pairing request.
- The tunnel address changes after every restart. The computer publishes the new address and
  its LAN addresses to ntfy.sh encrypted (ChaCha20-Poly1305) with a key only your devices
  know, under a topic derived from your server's secret key.
- File browsing over the API is limited to your home directory.
- Push notifications pass through a stateless Cloudflare Worker push relay (`push-relay/`)
  and Apple APNs, so they carry no chat content: only the event kind (`reply`, `approval`,
  `ask`, `error`, or `test`), interface language, and the chat id to open on tap. The relay
  maps event kinds to fixed strings and rejects arbitrary notification text.
- Your Apple Developer `.p8` key lives only in Cloudflare Worker Secrets (never in the
  repository or the desktop binary). Self-hosted builds can alternatively set a local `.p8`
  path in `~/.config/my-agents/config.json`.

### What stays visible

- Metadata: that you use the app, when, and roughly how much data flows.
- Chats still reach the model providers (Anthropic, OpenAI, Google), because the agents run
  on their servers. The encryption protects the path between the phone and the computer.
- Anyone with access to your unlocked computer or phone can read everything.

Recommendations:

- Keep remote access off if you don't use it.
- Pair by scanning the QR code. If you use **Copy link**, send it only through a channel you
  trust: the link contains the one-time code.
- Unpair lost or old devices right away.
- Never commit `~/.config/my-agents/config.json` (it holds the computer's secret key) or
  `.p8` keys anywhere.

## Reporting a vulnerability

Please report security problems privately through GitHub:
**Security → Report a vulnerability** on this repository. Don't open a public issue for
anything that could put users at risk.
