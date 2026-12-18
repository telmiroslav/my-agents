import test from "node:test";
import assert from "node:assert/strict";
import {
  handleRequest,
  signApnsJwt,
  pemToPkcs8,
  base64UrlEncode,
  buildApnsBody,
  validatePushRequest,
  RateLimiter,
  resetCaches,
} from "../src/index.js";

const VALID_TOKEN = "0123456789abcdef".repeat(4);

function arrayBufferToPem(pkcs8Buf) {
  const b64 = Buffer.from(pkcs8Buf).toString("base64");
  const lines = b64.match(/.{1,64}/g) || [];
  return `-----BEGIN PRIVATE KEY-----\n${lines.join("\n")}\n-----END PRIVATE KEY-----\n`;
}

function base64UrlDecode(str) {
  const pad = "=".repeat((4 - (str.length % 4)) % 4);
  const b64 = str.replace(/-/g, "+").replace(/_/g, "/") + pad;
  return new Uint8Array(Buffer.from(b64, "base64"));
}

async function makeTestKeyEnv() {
  const keyPair = await crypto.subtle.generateKey(
    { name: "ECDSA", namedCurve: "P-256" },
    true,
    ["sign", "verify"]
  );
  const pkcs8 = await crypto.subtle.exportKey("pkcs8", keyPair.privateKey);
  const pem = arrayBufferToPem(pkcs8);
  return {
    publicKey: keyPair.publicKey,
    env: {
      APNS_KEY_P8: pem,
      APNS_KEY_ID: "TESTKEY123",
      APNS_TEAM_ID: "TEAM123456",
      APNS_BUNDLE_ID: "com.example.myagents",
      ALLOW_SANDBOX: "true",
    },
  };
}

test("pemToPkcs8 handles multiline PEM and escaped-newline single-line PEM", async () => {
  const { env } = await makeTestKeyEnv();
  const a = pemToPkcs8(env.APNS_KEY_P8);
  const escaped = env.APNS_KEY_P8.replace(/\n/g, "\\n");
  const b = pemToPkcs8(escaped);
  assert.deepEqual(a, b);
  assert.ok(a.length > 60);
});

test("signApnsJwt produces a valid ES256 JWT verifiable with P-256 public key and caches for 50 min", async () => {
  resetCaches();
  const { publicKey, env } = await makeTestKeyEnv();

  const t0 = 1_700_000_000_000;
  const jwt1 = await signApnsJwt(env, t0);
  const parts = jwt1.split(".");
  assert.equal(parts.length, 3);

  const header = JSON.parse(Buffer.from(base64UrlDecode(parts[0])).toString("utf8"));
  const claims = JSON.parse(Buffer.from(base64UrlDecode(parts[1])).toString("utf8"));
  const sig = base64UrlDecode(parts[2]);

  assert.deepEqual(header, { alg: "ES256", kid: "TESTKEY123" });
  assert.deepEqual(claims, { iss: "TEAM123456", iat: 1_700_000_000 });
  assert.equal(sig.length, 64);

  const valid = await crypto.subtle.verify(
    { name: "ECDSA", hash: "SHA-256" },
    publicKey,
    sig,
    new TextEncoder().encode(`${parts[0]}.${parts[1]}`)
  );
  assert.equal(valid, true);

  // Within 50 minutes -> cached token returned verbatim.
  const jwt2 = await signApnsJwt(env, t0 + 49 * 60 * 1000);
  assert.equal(jwt2, jwt1);

  // After 50 minutes -> refreshed token with updated iat.
  const jwt3 = await signApnsJwt(env, t0 + 51 * 60 * 1000);
  assert.notEqual(jwt3, jwt1);
  const claims3 = JSON.parse(Buffer.from(base64UrlDecode(jwt3.split(".")[1])).toString("utf8"));
  assert.equal(claims3.iat, 1_700_000_000 + 51 * 60);
});

test("GET /health reports configured status without leaking secrets", async () => {
  const { env } = await makeTestKeyEnv();
  const r1 = await handleRequest(new Request("https://relay.example/health"), env);
  assert.equal(r1.status, 200);
  assert.deepEqual(await r1.json(), { ok: true, configured: true });

  const r2 = await handleRequest(new Request("https://relay.example/health"), {});
  assert.equal(r2.status, 200);
  assert.deepEqual(await r2.json(), { ok: true, configured: false });
});

test("validatePushRequest rejects arbitrary text, bad tokens, bad chat_id, and disabled sandbox", () => {
  assert.ok(validatePushRequest({ token: "short", kind: "reply" }, {}).error);
  assert.ok(validatePushRequest({ token: "z".repeat(64), kind: "reply" }, {}).error);
  assert.ok(validatePushRequest({ token: VALID_TOKEN, kind: "free text phishing" }, {}).error);
  assert.ok(
    validatePushRequest({ token: VALID_TOKEN, kind: "reply", chat_id: "hello world" }, {}).error
  );
  assert.equal(
    validatePushRequest(
      { token: VALID_TOKEN, kind: "reply", sandbox: true },
      { ALLOW_SANDBOX: "false" }
    ).status,
    403
  );

  const ok = validatePushRequest(
    {
      token: VALID_TOKEN.toUpperCase(),
      kind: "approval",
      lang: "ru",
      chat_id: "20260101-120000-abcdef",
      sandbox: true,
    },
    { ALLOW_SANDBOX: "true" }
  );
  assert.equal(ok.error, undefined);
  assert.deepEqual(ok.value, {
    token: VALID_TOKEN,
    kind: "approval",
    lang: "ru",
    chatId: "20260101-120000-abcdef",
    sandbox: true,
  });

  // Unknown language defaults to English.
  const enFallback = validatePushRequest({ token: VALID_TOKEN, kind: "reply", lang: "de" }, {});
  assert.equal(enFallback.value.lang, "en");
});

test("POST /v1/push delivers localized fixed alert to prod and sandbox APNs endpoints", async () => {
  resetCaches();
  const { env } = await makeTestKeyEnv();
  const calls = [];
  const fetchImpl = async (url, init) => {
    calls.push({ url, init });
    return new Response("", { status: 200 });
  };

  // Production Russian reply
  const resProd = await handleRequest(
    new Request("https://relay.example/v1/push", {
      method: "POST",
      headers: { "content-type": "application/json", "cf-connecting-ip": "203.0.113.10" },
      body: JSON.stringify({
        token: VALID_TOKEN,
        sandbox: false,
        kind: "reply",
        lang: "ru",
        chat_id: "chat-42",
        body: "THIS MUST BE IGNORED",
        title: "EVIL TITLE",
      }),
    }),
    env,
    { fetchImpl, rateLimiter: new RateLimiter(), nowMs: 1_700_000_000_000 }
  );
  assert.equal(resProd.status, 200);
  assert.deepEqual(await resProd.json(), { ok: true });
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, `https://api.push.apple.com/3/device/${VALID_TOKEN}`);
  assert.equal(calls[0].init.headers["apns-topic"], "com.example.myagents");
  assert.equal(calls[0].init.headers["apns-push-type"], "alert");
  assert.equal(calls[0].init.headers["apns-priority"], "10");
  assert.ok(calls[0].init.headers.authorization.startsWith("bearer "));
  assert.deepEqual(JSON.parse(calls[0].init.body), {
    aps: {
      alert: { title: "My Agents", body: "Агент ответил" },
      sound: "default",
    },
    kind: "reply",
    chat_id: "chat-42",
  });

  // Sandbox English test
  const resSb = await handleRequest(
    new Request("https://relay.example/v1/push", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ token: VALID_TOKEN, sandbox: true, kind: "test", lang: "en" }),
    }),
    env,
    { fetchImpl, rateLimiter: new RateLimiter(), nowMs: 1_700_000_001_000 }
  );
  assert.equal(resSb.status, 200);
  assert.equal(calls[1].url, `https://api.sandbox.push.apple.com/3/device/${VALID_TOKEN}`);
  assert.deepEqual(JSON.parse(calls[1].init.body), buildApnsBody({ kind: "test", lang: "en" }));
});

test("POST /v1/push refreshes JWT once on APNs 403 ExpiredProviderToken", async () => {
  resetCaches();
  const { env } = await makeTestKeyEnv();
  let attempt = 0;
  let now = 1_700_000_000_000;
  const authHeaders = [];

  const fetchImpl = async (_url, init) => {
    attempt++;
    authHeaders.push(init.headers.authorization);
    if (attempt === 1) {
      now += 2000;
      return new Response(JSON.stringify({ reason: "ExpiredProviderToken" }), { status: 403 });
    }
    return new Response("", { status: 200 });
  };

  const res = await handleRequest(
    new Request("https://relay.example/v1/push", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ token: VALID_TOKEN, kind: "ask", lang: "en" }),
    }),
    env,
    { fetchImpl, rateLimiter: new RateLimiter(), nowMs: () => now }
  );
  assert.equal(res.status, 200);
  assert.equal(attempt, 2);
  assert.notEqual(authHeaders[0], authHeaders[1]);
});

test("POST /v1/push maps APNs 410 Unregistered and 400 BadDeviceToken", async () => {
  resetCaches();
  const { env } = await makeTestKeyEnv();

  const r410 = await handleRequest(
    new Request("https://relay.example/v1/push", {
      method: "POST",
      body: JSON.stringify({ token: VALID_TOKEN, kind: "reply" }),
    }),
    env,
    {
      fetchImpl: async () => new Response(JSON.stringify({ reason: "Unregistered" }), { status: 410 }),
      rateLimiter: new RateLimiter(),
    }
  );
  assert.equal(r410.status, 410);
  assert.deepEqual(await r410.json(), { ok: false, error: "Unregistered", unregister: true });

  const r400 = await handleRequest(
    new Request("https://relay.example/v1/push", {
      method: "POST",
      body: JSON.stringify({ token: VALID_TOKEN, kind: "reply" }),
    }),
    env,
    {
      fetchImpl: async () => new Response(JSON.stringify({ reason: "BadDeviceToken" }), { status: 400 }),
      rateLimiter: new RateLimiter(),
    }
  );
  assert.equal(r400.status, 400);
  assert.deepEqual(await r400.json(), { ok: false, error: "BadDeviceToken", unregister: true });
});

test("POST /v1/push enforces per-token and per-IP rate limits and body size limit", async () => {
  resetCaches();
  const { env } = await makeTestKeyEnv();
  env.MAX_PER_TOKEN_PER_MIN = "2";
  env.MAX_PER_IP_PER_MIN = "10";
  const rl = new RateLimiter();
  const fetchImpl = async () => new Response("", { status: 200 });

  const mkReq = (body = JSON.stringify({ token: VALID_TOKEN, kind: "reply" })) =>
    new Request("https://relay.example/v1/push", {
      method: "POST",
      headers: { "cf-connecting-ip": "203.0.113.5" },
      body,
    });

  // Oversized payload rejected before hitting APNs
  const big = await handleRequest(mkReq("x".repeat(3000)), env, { fetchImpl, rateLimiter: rl });
  assert.equal(big.status, 413);

  const t0 = 1_700_000_000_000;
  assert.equal((await handleRequest(mkReq(), env, { fetchImpl, rateLimiter: rl, nowMs: t0 })).status, 200);
  assert.equal((await handleRequest(mkReq(), env, { fetchImpl, rateLimiter: rl, nowMs: t0 + 1000 })).status, 200);

  const limited = await handleRequest(mkReq(), env, { fetchImpl, rateLimiter: rl, nowMs: t0 + 2000 });
  assert.equal(limited.status, 429);
  assert.ok(Number(limited.headers.get("retry-after")) >= 1);

  // After the 60s window passes, requests succeed again.
  assert.equal(
    (await handleRequest(mkReq(), env, { fetchImpl, rateLimiter: rl, nowMs: t0 + 61_000 })).status,
    200
  );
});

test("base64UrlEncode matches RFC 4648 without padding", () => {
  assert.equal(base64UrlEncode(new Uint8Array([])), "");
  assert.equal(base64UrlEncode(new TextEncoder().encode("foobar")), "Zm9vYmFy");
  assert.equal(base64UrlEncode(new Uint8Array([0xfb, 0xff])), "-_8");
});
