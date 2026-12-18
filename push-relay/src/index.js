// Stateless Cloudflare Worker push relay for My Agents (Apple APNs over HTTP/2).
//
// Secrets (set via `wrangler secret put`):
//   APNS_KEY_P8     — contents of AuthKey_XXXXXXXXXX.p8 (PKCS#8 ECDSA P-256 PEM)
//   APNS_KEY_ID     — 10-char Apple Key ID
//   APNS_TEAM_ID    — 10-char Apple Team ID
//   APNS_BUNDLE_ID  — iOS app Bundle Identifier
//
// Optional plain vars:
//   ALLOW_SANDBOX         — "true" (default) or "false"
//   MAX_PER_TOKEN_PER_MIN — default 30
//   MAX_PER_IP_PER_MIN    — default 60

const MAX_BODY_BYTES = 2048;
const JWT_TTL_MS = 50 * 60 * 1000; // Apple allows up to 60 min; refresh at 50 min.
const RATE_WINDOW_MS = 60 * 1000;
const DEFAULT_MAX_PER_TOKEN = 30;
const DEFAULT_MAX_PER_IP = 60;
const MAX_RATE_BUCKETS = 4096;

const APNS_PROD_ORIGIN = "https://api.push.apple.com";
const APNS_SANDBOX_ORIGIN = "https://api.sandbox.push.apple.com";

const TOKEN_RE = /^[0-9a-fA-F]{64,256}$/;
const CHAT_ID_RE = /^[A-Za-z0-9._:-]{1,128}$/;

// Fixed alert copy per event kind. Callers cannot inject arbitrary notification text.
export const MESSAGES = Object.freeze({
  ru: Object.freeze({
    reply: "Агент ответил",
    approval: "Агент просит разрешение",
    ask: "Агент задал вопрос",
    error: "Ошибка в чате",
    test: "Тестовое push-уведомление",
  }),
  en: Object.freeze({
    reply: "The agent replied",
    approval: "The agent asks for permission",
    ask: "The agent asked a question",
    error: "An error in a chat",
    test: "Test push notification",
  }),
});

const VALID_KINDS = new Set(Object.keys(MESSAGES.en));

export class RateLimiter {
  constructor() {
    this.buckets = new Map();
  }

  /**
   * Fixed-window sliding-timestamp check. Returns `{ allowed, retryAfterSec }`.
   */
  check(key, limit, nowMs = Date.now()) {
    if (!key || limit <= 0) {
      return { allowed: true, retryAfterSec: 0 };
    }
    if (this.buckets.size >= MAX_RATE_BUCKETS) {
      this.prune(nowMs);
    }
    const cutoff = nowMs - RATE_WINDOW_MS;
    const prev = this.buckets.get(key);
    const recent = prev ? prev.filter((ts) => ts > cutoff) : [];
    if (recent.length >= limit) {
      const oldest = recent[0];
      const retryAfterSec = Math.max(1, Math.ceil((oldest + RATE_WINDOW_MS - nowMs) / 1000));
      this.buckets.set(key, recent);
      return { allowed: false, retryAfterSec };
    }
    recent.push(nowMs);
    this.buckets.set(key, recent);
    return { allowed: true, retryAfterSec: 0 };
  }

  prune(nowMs = Date.now()) {
    const cutoff = nowMs - RATE_WINDOW_MS;
    for (const [k, stamps] of this.buckets) {
      const kept = stamps.filter((ts) => ts > cutoff);
      if (kept.length === 0) {
        this.buckets.delete(k);
      } else {
        this.buckets.set(k, kept);
      }
    }
    // Hard cap if still full under heavy unique-key traffic.
    while (this.buckets.size >= MAX_RATE_BUCKETS) {
      const firstKey = this.buckets.keys().next().value;
      if (firstKey === undefined) break;
      this.buckets.delete(firstKey);
    }
  }
}

const defaultRateLimiter = new RateLimiter();

// Per-isolate caches (Apple penalizes regenerating provider JWT on every push).
let cachedCryptoKey = null; // { fingerprint: string, key: CryptoKey }
let cachedJwt = null; // { fingerprint: string, jwt: string, createdAtMs: number }

export function resetCaches() {
  cachedCryptoKey = null;
  cachedJwt = null;
}

export function base64UrlEncode(bytes) {
  let binary = "";
  for (let i = 0; i < bytes.length; i++) {
    binary += String.fromCharCode(bytes[i]);
  }
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

export function pemToPkcs8(rawPem) {
  if (typeof rawPem !== "string" || !rawPem.trim()) {
    throw new Error("APNS_KEY_P8 is empty");
  }
  const normalized = rawPem.replace(/\\n/g, "\n");
  const b64 = normalized
    .replace(/-----BEGIN [A-Z0-9 ]+-----/g, "")
    .replace(/-----END [A-Z0-9 ]+-----/g, "")
    .replace(/\s+/g, "");
  if (!b64) {
    throw new Error("APNS_KEY_P8 has no base64 key material");
  }
  const binary = atob(b64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

async function importSigningKey(rawPem) {
  const pkcs8 = pemToPkcs8(rawPem);
  const digestBuf = await crypto.subtle.digest("SHA-256", pkcs8);
  const fingerprint = base64UrlEncode(new Uint8Array(digestBuf));
  if (cachedCryptoKey && cachedCryptoKey.fingerprint === fingerprint) {
    return cachedCryptoKey;
  }
  const key = await crypto.subtle.importKey(
    "pkcs8",
    pkcs8,
    { name: "ECDSA", namedCurve: "P-256" },
    false,
    ["sign"]
  );
  cachedCryptoKey = { fingerprint, key };
  return cachedCryptoKey;
}

export async function signApnsJwt(env, nowMs = Date.now(), forceRefresh = false) {
  const keyP8 = (env?.APNS_KEY_P8 || "").trim();
  const keyId = (env?.APNS_KEY_ID || "").trim();
  const teamId = (env?.APNS_TEAM_ID || "").trim();
  if (!keyP8 || !keyId || !teamId) {
    throw new Error("APNs secrets are not configured");
  }

  const { fingerprint: keyFp, key } = await importSigningKey(keyP8);
  const jwtFp = `${teamId}:${keyId}:${keyFp}`;

  if (
    !forceRefresh &&
    cachedJwt &&
    cachedJwt.fingerprint === jwtFp &&
    nowMs - cachedJwt.createdAtMs < JWT_TTL_MS &&
    nowMs >= cachedJwt.createdAtMs
  ) {
    return cachedJwt.jwt;
  }

  const encoder = new TextEncoder();
  const iat = Math.floor(nowMs / 1000);
  const headerB64 = base64UrlEncode(
    encoder.encode(JSON.stringify({ alg: "ES256", kid: keyId }))
  );
  const claimsB64 = base64UrlEncode(
    encoder.encode(JSON.stringify({ iss: teamId, iat }))
  );
  const signingInput = `${headerB64}.${claimsB64}`;

  // W3C WebCrypto ECDSA returns raw IEEE P1363 (r || s, 64 bytes for P-256),
  // which is the exact format required by JWT ES256 (RFC 7518 §3.4).
  const sigBuf = await crypto.subtle.sign(
    { name: "ECDSA", hash: "SHA-256" },
    key,
    encoder.encode(signingInput)
  );
  const sigBytes = new Uint8Array(sigBuf);
  if (sigBytes.length !== 64) {
    throw new Error(`unexpected ES256 signature length: ${sigBytes.length}`);
  }

  const jwt = `${signingInput}.${base64UrlEncode(sigBytes)}`;
  cachedJwt = { fingerprint: jwtFp, jwt, createdAtMs: nowMs };
  return jwt;
}

export function isConfigured(env) {
  return Boolean(
    env?.APNS_KEY_P8?.trim() &&
      env?.APNS_KEY_ID?.trim() &&
      env?.APNS_TEAM_ID?.trim() &&
      env?.APNS_BUNDLE_ID?.trim()
  );
}

export function validatePushRequest(payload, env) {
  if (!payload || typeof payload !== "object" || Array.isArray(payload)) {
    return { error: "expected JSON object", status: 400 };
  }

  const rawToken = typeof payload.token === "string" ? payload.token.trim() : "";
  if (!TOKEN_RE.test(rawToken)) {
    return { error: "invalid token", status: 400 };
  }
  const token = rawToken.toLowerCase();

  const kind = typeof payload.kind === "string" ? payload.kind.trim() : "";
  if (!VALID_KINDS.has(kind)) {
    return { error: "invalid kind", status: 400 };
  }

  const lang = payload.lang === "ru" ? "ru" : "en";

  let chatId = undefined;
  if (payload.chat_id !== undefined && payload.chat_id !== null && payload.chat_id !== "") {
    if (typeof payload.chat_id !== "string" || !CHAT_ID_RE.test(payload.chat_id)) {
      return { error: "invalid chat_id", status: 400 };
    }
    chatId = payload.chat_id;
  }

  const sandbox = payload.sandbox === true;
  if (sandbox && String(env?.ALLOW_SANDBOX ?? "true").toLowerCase() === "false") {
    return { error: "sandbox disabled", status: 403 };
  }

  return { value: { token, kind, lang, chatId, sandbox } };
}

export function buildApnsBody({ kind, lang, chatId }) {
  const dict = MESSAGES[lang] || MESSAGES.en;
  const body = {
    aps: {
      alert: {
        title: "My Agents",
        body: dict[kind],
      },
      sound: "default",
    },
    kind,
  };
  if (chatId) {
    body.chat_id = chatId;
  }
  return body;
}

function jsonResponse(obj, status = 200, extraHeaders = {}) {
  return new Response(JSON.stringify(obj), {
    status,
    headers: {
      "content-type": "application/json; charset=utf-8",
      "cache-control": "no-store",
      ...extraHeaders,
    },
  });
}

function parseLimit(raw, fallback) {
  const n = Number.parseInt(String(raw ?? ""), 10);
  return Number.isFinite(n) && n > 0 ? n : fallback;
}

async function readJsonLimited(request) {
  const lenHeader = request.headers.get("content-length");
  if (lenHeader) {
    const declared = Number.parseInt(lenHeader, 10);
    if (Number.isFinite(declared) && declared > MAX_BODY_BYTES) {
      return { error: "payload too large", status: 413 };
    }
  }
  const buf = await request.arrayBuffer();
  if (buf.byteLength > MAX_BODY_BYTES) {
    return { error: "payload too large", status: 413 };
  }
  try {
    const text = new TextDecoder().decode(buf);
    return { data: JSON.parse(text) };
  } catch {
    return { error: "invalid json", status: 400 };
  }
}

async function sendToApns(env, req, { fetchImpl, nowMs }, forceRefreshJwt = false) {
  const jwt = await signApnsJwt(env, nowMs, forceRefreshJwt);
  const origin = req.sandbox ? APNS_SANDBOX_ORIGIN : APNS_PROD_ORIGIN;
  const url = `${origin}/3/device/${req.token}`;
  const bundleId = env.APNS_BUNDLE_ID.trim();
  const bodyStr = JSON.stringify(buildApnsBody(req));

  const resp = await fetchImpl(url, {
    method: "POST",
    headers: {
      authorization: `bearer ${jwt}`,
      "apns-topic": bundleId,
      "apns-push-type": "alert",
      "apns-priority": "10",
      "content-type": "application/json",
    },
    body: bodyStr,
  });

  if (resp.status === 200) {
    return { status: 200, reason: "" };
  }

  let reason = "";
  try {
    const errJson = await resp.json();
    if (errJson && typeof errJson.reason === "string") {
      reason = errJson.reason;
    }
  } catch {
    // Ignore non-JSON error body from APNs.
  }
  return { status: resp.status, reason };
}

export async function handleRequest(request, env, opts = {}) {
  const fetchImpl = opts.fetchImpl || fetch;
  const nowMs = typeof opts.nowMs === "function" ? opts.nowMs() : (opts.nowMs ?? Date.now());
  const rateLimiter = opts.rateLimiter || defaultRateLimiter;

  const url = new URL(request.url);

  if (url.pathname === "/health" || url.pathname === "/") {
    if (request.method !== "GET" && request.method !== "HEAD") {
      return jsonResponse({ ok: false, error: "method not allowed" }, 405, { allow: "GET, HEAD" });
    }
    return jsonResponse({ ok: true, configured: isConfigured(env) }, 200);
  }

  if (url.pathname !== "/v1/push") {
    return jsonResponse({ ok: false, error: "not found" }, 404);
  }

  if (request.method !== "POST") {
    return jsonResponse({ ok: false, error: "method not allowed" }, 405, { allow: "POST" });
  }

  if (!isConfigured(env)) {
    return jsonResponse({ ok: false, error: "relay not configured" }, 503);
  }

  const clientIp = request.headers.get("cf-connecting-ip")?.trim() || "";
  if (clientIp) {
    const ipLimit = parseLimit(env?.MAX_PER_IP_PER_MIN, DEFAULT_MAX_PER_IP);
    const ipCheck = rateLimiter.check(`ip:${clientIp}`, ipLimit, nowMs);
    if (!ipCheck.allowed) {
      return jsonResponse({ ok: false, error: "rate_limited" }, 429, {
        "retry-after": String(ipCheck.retryAfterSec),
      });
    }
  }

  const parsedBody = await readJsonLimited(request);
  if (parsedBody.error) {
    return jsonResponse({ ok: false, error: parsedBody.error }, parsedBody.status);
  }

  const validated = validatePushRequest(parsedBody.data, env);
  if (validated.error) {
    return jsonResponse({ ok: false, error: validated.error }, validated.status);
  }
  const req = validated.value;

  const tokenLimit = parseLimit(env?.MAX_PER_TOKEN_PER_MIN, DEFAULT_MAX_PER_TOKEN);
  const tokCheck = rateLimiter.check(`tok:${req.token}`, tokenLimit, nowMs);
  if (!tokCheck.allowed) {
    return jsonResponse({ ok: false, error: "rate_limited" }, 429, {
      "retry-after": String(tokCheck.retryAfterSec),
    });
  }

  let result;
  try {
    result = await sendToApns(env, req, { fetchImpl, nowMs }, false);
    if (result.status === 403 && result.reason === "ExpiredProviderToken") {
      cachedJwt = null;
      result = await sendToApns(env, req, { fetchImpl, nowMs }, true);
    }
  } catch {
    return jsonResponse({ ok: false, error: "apns_upstream_error" }, 502);
  }

  if (result.status === 200) {
    return jsonResponse({ ok: true }, 200);
  }

  if (result.status === 410) {
    return jsonResponse(
      { ok: false, error: result.reason || "Unregistered", unregister: true },
      410
    );
  }

  if (result.status === 400) {
    return jsonResponse(
      {
        ok: false,
        error: result.reason || "BadRequest",
        unregister: result.reason === "BadDeviceToken",
      },
      400
    );
  }

  if (result.status === 429) {
    return jsonResponse({ ok: false, error: result.reason || "TooManyRequests" }, 429);
  }

  return jsonResponse(
    { ok: false, error: result.reason || `APNs HTTP ${result.status}` },
    502
  );
}

export default {
  async fetch(request, env) {
    return handleRequest(request, env);
  },
};
