# My Agents for iOS

Native client for iPhone and iPad (iOS 17+, Swift 5.9+, plain SwiftUI, no third-party
packages). It is a thin client for the server built into the desktop app (`src/remote`).

## 1. Open the project

1. Clone the repository on a Mac with **Xcode 15** or newer.
2. Open `ios/MyAgents.xcodeproj`, or regenerate it from `project.yml` with
   [XcodeGen](https://github.com/yonaskolb/XcodeGen): `brew install xcodegen && xcodegen generate`.

## 2. Signing

1. Add your Apple ID in **Xcode → Settings → Accounts**.
2. Select the **MyAgents** target → **Signing & Capabilities**, pick your **Team**.
3. Set a unique **Bundle Identifier**, e.g. `com.yourname.myagents` (the default
   `com.myagents.ios` is only a placeholder).
4. Connect your iPhone, select it as the run destination and press **Run (⌘R)**. On the
   phone, enable **Developer Mode** and trust the developer certificate if asked.

With a free Apple ID (Personal Team) the app works for 7 days and push notifications are
not available. A paid Apple Developer membership removes both limits and enables TestFlight
(**Product → Archive → Distribute App → TestFlight**).

## 3. Push notifications (optional)

The app already declares the `aps-environment` entitlement.
All notification toggles live in the iOS app (**Settings → Notifications**); no push toggles
or APNs keys are needed in the desktop app UI.

### App Store / shared build (Cloudflare Worker Push Relay)

1. Deploy `push-relay/` to Cloudflare Workers (free tier) and store your Apple `.p8` key,
   `Key ID`, `Team ID`, and `Bundle ID` as Worker secrets — see [push-relay/README.md](../push-relay/README.md).
2. Point the desktop app at the deployed Worker URL (`DEFAULT_PUSH_RELAY_URL` in
   `src/remote/apns.rs`, `MY_AGENTS_PUSH_RELAY_URL`, or `remote.apns.relay_url` in
   `~/.config/my-agents/config.json`).
3. In the iOS app, open **Settings → Notifications → Push notifications (APNs)** and allow
   notifications.

### Own Xcode build (direct `.p8`, no Worker)

If you build the iOS app only for yourself under your own Apple Developer account, you can
configure direct APNs delivery in `~/.config/my-agents/config.json` under `remote.apns`
(`key_path`, `key_id`, `team_id`, `bundle_id`).

Debug builds from Xcode use the APNs sandbox, TestFlight and release builds use production;
the app tells the server which one to use.

## 4. Pairing

1. On the computer, open **Settings → Remote access** in My Agents and turn it on. It shows a QR code.
2. In the iOS app, tap **Scan QR**. Without a camera, press **Copy link** under the QR code on the
   computer and paste the `myagents://pair?…` link into the app.
3. Allow **Local Network** access when iOS asks.

You scan the QR code once. The QR code carries the computer's public key, so the phone checks
that it talks to that computer, and everything between them is end-to-end encrypted (see
[SECURITY.md](../SECURITY.md)). The phone picks the route by itself:

- **Same Wi-Fi**: directly to the computer's LAN address, e.g. `192.168.1.42:8787`.
- **Anywhere else** (mobile data, another Wi-Fi): through the built-in Cloudflare tunnel,
  nothing to install. After a restart the tunnel gets a new address; the phone finds it on
  its own.

When the phone joins the home Wi-Fi it switches to the direct route without dropping
requests in progress; when it leaves, it moves to the tunnel. **Settings** in the app shows
the current route.

Phones paired with an older version (access token) have to be paired again.

## 5. Building from Linux on a remote Mac

The scripts in `ios/tools/` copy `ios/` to a Mac over SSH, build it with XcodeGen and run
tests. The Mac needs Xcode, XcodeGen and key-based SSH login. By default the SSH host is
`mac` (an alias in `~/.ssh/config`); override it with `MAC_HOST=user@host`.

- `./ios/tools/mac-build.sh` — build the app and tests for the simulator; the regenerated
  `project.pbxproj` is copied back.
- `./ios/tools/ui-test.sh [test ids…]` — unit and UI tests in a visible simulator against a
  local fixture server with made-up chats and keys (`cargo test ui_fixture_server`). Pick a simulator
  with `SIM_UDID=…`, otherwise the first available iPhone is used. Screenshots go to
  `/tmp/myagents-uitest-local`.
- `./ios/tools/device-prepare.sh` — prepare a signed copy for a real iPhone and open it in
  Xcode; then pick the phone and press Run.
- `./ios/tools/make-fixtures.sh` — refresh the JSON fixtures in `MyAgentsTests/Fixtures`
  after changing the server protocol; the requests go through the same encrypted channel as
  the phone's (`cargo test dump_ios_fixtures`).
- `./ios/tools/keep-awake.sh` — keep the Mac awake for 8 hours during long runs.

`ios/design-prototype/` is a clickable HTML mockup of the app used during design; open
`index.html` in a browser.
