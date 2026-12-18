# My Agents Push Relay (Cloudflare Worker)

Stateless, zero-database push relay that forwards My Agents notifications to Apple APNs over HTTP/2 using your Apple Developer `.p8` key stored in Cloudflare Worker Secrets.

## Why a relay?

When distributing the iOS app through the App Store or TestFlight, Apple requires every APNs push to be signed with the app publisher's private `.p8` key. That key must never be bundled into the desktop app or repository.

Instead, the desktop app sends only the event type (`reply`, `approval`, `ask`, `error`, or `test`), language (`ru`/`en`), optional `chat_id`, and the paired phone's APNs device token to this Worker. No chat messages, file paths, or arbitrary notification text are ever accepted or forwarded.

## Deploy on Cloudflare Workers (free tier: 100,000 requests/day)

1. Log in to Cloudflare:
   ```bash
   cd push-relay
   npx wrangler login
   ```

2. Upload your Apple APNs secrets (encrypted by Cloudflare, never stored in git):
   ```bash
   npx wrangler secret put APNS_KEY_P8 < /path/to/AuthKey_XXXXXXXXXX.p8
   npx wrangler secret put APNS_KEY_ID
   npx wrangler secret put APNS_TEAM_ID
   npx wrangler secret put APNS_BUNDLE_ID
   ```

3. Deploy:
   ```bash
   npx wrangler deploy
   ```

   Wrangler prints the live Worker URL, e.g. `https://my-agents-push.<subdomain>.workers.dev`.

4. Verify it is live and configured:
   ```bash
   curl https://my-agents-push.<subdomain>.workers.dev/health
   # {"ok":true,"configured":true}
   ```

5. Point the desktop app at your relay URL:
   - Set `DEFAULT_PUSH_RELAY_URL` in `src/remote/apns.rs` (for release builds), or
   - Override per machine via `MY_AGENTS_PUSH_RELAY_URL` environment variable or `remote.apns.relay_url` in `~/.config/my-agents/config.json`.

## Local tests

Requires Node.js 20+:

```bash
node --test push-relay/test/index.test.js
```
