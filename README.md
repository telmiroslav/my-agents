# My Agents

[Русская версия](README.ru.md)

A desktop chat app for **Claude Code**, **Codex CLI** and **Antigravity CLI**, plus a
native **iOS client** to drive it from your phone.

It looks like a normal chat, but every model is run by its own official CLI, with its own
login, tools and permissions. You never see a terminal. Written in Rust with
[egui](https://github.com/emilk/egui); the iOS app is plain SwiftUI with no third-party
dependencies.

> Status: early and opinionated. The desktop app targets **Linux** (Wayland or X11).
> The UI is available in Russian and English.

## Features

**Chats and projects**
- Your own folder tree: add folders, group them, drag and drop, independent of where they
  live on disk. Each folder's chats are listed under it, and the agent works only inside it.
- "No folder" chats with a private scratch directory, pinned chats, per-chat drafts.
- Import conversations from Claude Code / Claude Desktop; they continue with native `--resume`.
- Markdown, thinking blocks, tool calls with expandable output, permission and question
  cards, attachments (files, images, clipboard, drag and drop), built-in file viewer.
- Send follow-ups while the agent is still working (steer or queue).

**Models and accounts**
- Account pools: several accounts per provider. A chat sticks to one account while it has
  quota; when it runs out, the next request (with history) moves to the next account. A
  reply cut off by a limit is retried on another account automatically.
- Switch models mid-chat. Same provider: the native CLI continues the session. Another
  provider: history is handed over through `.my-agents/<id>/history.md`.
- Native reasoning levels taken from each CLI, Ultracode (Claude Code), fast mode (Codex).
- Usage limits per provider and per account, context usage per chat.
- MCP servers and skills managed in one place and synced between accounts.

**Extras**
- Local voice dictation (optional): Parakeet v3 via `sherpa-onnx`, Russian and English.
- Desktop notifications when an agent finishes, asks for permission or asks a question.

**Remote access and iOS**
- Built-in server (off by default). Pair a phone once by scanning a QR code.
- End-to-end encryption between the phone and the computer (X25519 + ChaCha20-Poly1305,
  keys exchanged through the QR code): Cloudflare, your ISP and the local network see only
  encrypted bytes.
- At home the phone connects directly over Wi-Fi; elsewhere it goes through a built-in
  Cloudflare quick tunnel that starts and stops with the app. The current tunnel address is
  published encrypted through [ntfy.sh](https://ntfy.sh), so the phone reconnects after a
  restart without a new QR code.
- Push notifications to locked iPhones via a stateless Cloudflare Worker push relay (`push-relay/`),
  carrying only the event kind and chat id (no chat content), controlled directly from the iPhone app.
- iOS 17+ client: chats, approvals, questions, model picker, attachments, limits.

## How it works

| Agent | CLI mode | Models and levels | Limits | Login |
|---|---|---|---|---|
| Claude | `claude -p` stream-json, permissions via `--permission-prompt-tool stdio` | `initialize` response | `get_usage` control request | `claude auth login` |
| GPT | `codex app-server` (JSON-RPC, like the Codex editor extension) | `model/list` | `account/rateLimits/read` | `account/login/start` |
| Gemini | `agy acp` (Agent Client Protocol) | model variants from `session/new` | `agy usage --json` | `agy login` |

The first account of each provider uses the CLI's normal profile, the same one you use in
a terminal. Additional accounts get their own profile in
`~/.local/share/my-agents/accounts/<id>` (via `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, and
`--gemini-dir` + `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`).

Where data lives:

| What | Where |
|---|---|
| Settings, paired devices | `~/.config/my-agents/config.json` |
| Extra account profiles, "no folder" chats, tools | `~/.local/share/my-agents/` |
| Chat transcripts | `<project folder>/.my-agents/<id>/session.json` (with its own `.gitignore`) |

## Requirements

- Linux with Wayland or X11, Rust stable.
- At least one agent CLI installed and logged in: `claude`, `codex` or `agy`.
- Optional: `ffmpeg`/`ffprobe` (audio and video), `pdftoppm` (PDF previews),
  `wl-clipboard` (clipboard images), `notify-send` (notifications), `uv` or `python3`
  (dictation; a private venv is created on first use), `cloudflared` (downloaded
  automatically if missing), `curl` (push relay) and `openssl` (optional direct `.p8` APNs).
- **Settings → Browser** talks to an external Chromium bridge that is not part of this
  repository; point `MY_AGENTS_BROWSER_MCP_DIR` at its folder (default
  `~/.local/share/my-agents/browser-mcp`).

## Build and run

```bash
cargo build --release
./target/release/my-agents
```

Install for the current user (app launcher entry and icon):

```bash
install -Dm755 target/release/my-agents ~/.local/bin/my-agents
install -Dm644 assets/my-agents.desktop ~/.local/share/applications/my-agents.desktop
install -Dm644 assets/my-agents.svg ~/.local/share/icons/hicolor/scalable/apps/my-agents.svg
```

Custom window title (handy with two copies open):
`MY_AGENTS_TITLE=agents-test ./target/release/my-agents`.

Tests: `cargo test`.

## iOS app

See [ios/README.md](ios/README.md) for building, signing, push notifications and pairing.

## Project layout

```
src/            desktop app (Rust)
  proto/        drivers for claude / codex / agy
  remote/       end-to-end encrypted server, QR pairing, tunnel, push sender
  ui/           egui interface
ios/            SwiftUI client, tests, XcodeGen spec, Mac build scripts
push-relay/     stateless Cloudflare Worker forwarding fixed-copy pushes to Apple APNs
assets/         icons and .desktop entry
vendor/         patched copy of egui_commonmark
```

## Security

Remote access gives a paired phone control over your agents and the files they can reach.
Read [SECURITY.md](SECURITY.md) before turning it on.

## Authors

Built by [@telmiroslav](https://github.com/telmiroslav) together with AI coding agents:

- **Claude** (Anthropic), via Claude Code
- **GPT** (OpenAI), via Codex CLI
- **Gemini** (Google), via Antigravity CLI

## License

[MIT](LICENSE). `vendor/egui_commonmark` is a patched copy of
[egui_commonmark](https://github.com/lampsitter/egui_commonmark), MIT/Apache-2.0.

This project is not affiliated with or endorsed by Anthropic, OpenAI or Google. Claude,
Codex, ChatGPT, Gemini and Antigravity are trademarks of their respective owners; their
logos are used only to label the corresponding provider.
