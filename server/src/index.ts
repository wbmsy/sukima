// sukima sync server: a vault for end-to-end encrypted records.
//
// Records are encrypted on the devices; this Worker only stores and returns
// them, ordered by a sequence number. It never decrypts anything (it has no
// key). Writes follow last-writer-wins on (updated_at, device_id), the same
// rule the devices use.

export interface Env {
  DB: D1Database;
  /** Bearer token the devices send (a Worker secret, at least 32 characters). */
  SYNC_TOKEN?: string;
}

/** Most records accepted in one push, and returned by one pull. */
const MAX_PUSH = 200;
const MAX_PULL = 500;
const MAX_CIPHERTEXT = 64 * 1024;
const MAX_BODY = 4 * 1024 * 1024;

const KINDS = new Set(["task", "event", "gap_log"]);
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const HLC = /^[0-9a-f]{16}-[0-9a-f]{8}$/;
const DEVICE = /^[A-Za-z0-9-]{1,64}$/;
const BASE64 = /^[A-Za-z0-9+/]*={0,2}$/;

export interface WireRecord {
  id: string;
  kind: string;
  updated_at: string;
  deleted: boolean;
  device_id: string;
  nonce: string;
  ciphertext: string;
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    try {
      return await handle(request, env);
    } catch (e) {
      if (e instanceof HttpError) return error(e.status, e.message);
      console.error("unhandled", e instanceof Error ? e.message : "unknown error");
      return error(500, "internal error");
    }
  },
} satisfies ExportedHandler<Env>;

class HttpError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
  }
}

async function handle(request: Request, env: Env): Promise<Response> {
  if (!env.SYNC_TOKEN || env.SYNC_TOKEN.length < 32) {
    // Fail closed: without a proper token nobody gets in.
    return error(503, "SYNC_TOKEN is not set");
  }
  if (!(await authorized(request, env.SYNC_TOKEN))) {
    return error(401, "unauthorized");
  }
  const url = new URL(request.url);
  const route = `${request.method} ${url.pathname}`;
  switch (route) {
    case "GET /v1/meta":
      return json(await readMeta(env.DB));
    case "POST /v1/meta":
      return json(await initMeta(env.DB, await body(request)));
    case "POST /v1/push":
      return json(await push(env.DB, await body(request)));
    case "GET /v1/pull":
      return json(await pull(env.DB, url.searchParams));
    default:
      return error(404, "not found");
  }
}

/** Compares the bearer token in constant time (hashes first, so lengths match). */
async function authorized(request: Request, token: string): Promise<boolean> {
  const header = request.headers.get("Authorization") ?? "";
  const given = header.startsWith("Bearer ") ? header.slice(7) : "";
  const enc = new TextEncoder();
  const [a, b] = await Promise.all([
    crypto.subtle.digest("SHA-256", enc.encode(given)),
    crypto.subtle.digest("SHA-256", enc.encode(token)),
  ]);
  return crypto.subtle.timingSafeEqual(a, b);
}

async function body(request: Request): Promise<unknown> {
  const text = await request.text();
  if (text.length > MAX_BODY) throw new HttpError(413, "body too large");
  try {
    return JSON.parse(text);
  } catch {
    throw new HttpError(400, "body is not JSON");
  }
}

// ---- meta ----

interface Meta {
  kdf_salt: string | null;
  kdf: string | null;
  key_check: string | null;
}

const META_KEYS = ["kdf_salt", "kdf", "key_check"] as const;

async function readMeta(db: D1Database): Promise<Meta> {
  const { results } = await db
    .prepare("SELECT key, value FROM meta WHERE key IN ('kdf_salt', 'kdf', 'key_check')")
    .all<{ key: string; value: string }>();
  const meta: Meta = { kdf_salt: null, kdf: null, key_check: null };
  for (const { key, value } of results) {
    if ((META_KEYS as readonly string[]).includes(key)) meta[key as keyof Meta] = value;
  }
  return meta;
}

/**
 * Sets the key derivation parameters and the key check, once. The first
 * device to connect sets them; later calls change nothing and return what
 * is stored, so two devices racing still end up with the same values.
 */
async function initMeta(db: D1Database, input: unknown): Promise<Meta> {
  const m = input as Partial<Record<(typeof META_KEYS)[number], unknown>>;
  for (const key of META_KEYS) {
    const v = m?.[key];
    if (typeof v !== "string" || v.length === 0 || v.length > 256) {
      throw new HttpError(400, `invalid ${key}`);
    }
  }
  await db
    .prepare(
      `INSERT INTO meta (key, value)
       SELECT k, v FROM (SELECT ?1 AS k, ?2 AS v UNION ALL SELECT ?3, ?4 UNION ALL SELECT ?5, ?6)
       WHERE NOT EXISTS (SELECT 1 FROM meta WHERE key = 'kdf_salt')`,
    )
    .bind("kdf_salt", m.kdf_salt, "kdf", m.kdf, "key_check", m.key_check)
    .run();
  return readMeta(db);
}

// ---- records ----

function validRecord(r: unknown): r is WireRecord {
  const x = r as Record<string, unknown>;
  return (
    typeof x === "object" &&
    x !== null &&
    typeof x.id === "string" &&
    UUID.test(x.id) &&
    typeof x.kind === "string" &&
    KINDS.has(x.kind) &&
    typeof x.updated_at === "string" &&
    HLC.test(x.updated_at) &&
    typeof x.deleted === "boolean" &&
    typeof x.device_id === "string" &&
    DEVICE.test(x.device_id) &&
    typeof x.nonce === "string" &&
    x.nonce.length === 32 &&
    BASE64.test(x.nonce) &&
    typeof x.ciphertext === "string" &&
    x.ciphertext.length > 0 &&
    x.ciphertext.length <= MAX_CIPHERTEXT &&
    BASE64.test(x.ciphertext)
  );
}

/**
 * Stores records whose (updated_at, device_id) is newer than the stored one.
 * One statement for the whole batch (D1 limits queries and bound parameters
 * per request), so it is also atomic.
 */
async function push(db: D1Database, input: unknown): Promise<{ accepted: number }> {
  const records = (input as { records?: unknown })?.records;
  if (!Array.isArray(records) || records.length > MAX_PUSH) {
    throw new HttpError(400, `records must be an array of at most ${MAX_PUSH}`);
  }
  if (!records.every(validRecord)) throw new HttpError(400, "invalid record");
  if (records.length === 0) return { accepted: 0 };
  const rows = records.map((r) => ({
    id: r.id,
    kind: r.kind,
    updated_at: r.updated_at,
    deleted: r.deleted ? 1 : 0,
    device_id: r.device_id,
    nonce: r.nonce,
    ciphertext: r.ciphertext,
  }));
  const result = await db
    .prepare(
      `INSERT INTO records (id, kind, updated_at, deleted, device_id, nonce, ciphertext, seq)
       SELECT json_extract(r.value, '$.id'), json_extract(r.value, '$.kind'), json_extract(r.value, '$.updated_at'),
              json_extract(r.value, '$.deleted'), json_extract(r.value, '$.device_id'), json_extract(r.value, '$.nonce'),
              json_extract(r.value, '$.ciphertext'),
              (SELECT coalesce(max(seq), 0) FROM records) + r.key + 1
       FROM json_each(?1) AS r WHERE true
       ON CONFLICT (id) DO UPDATE SET
         kind = excluded.kind, updated_at = excluded.updated_at,
         deleted = excluded.deleted, device_id = excluded.device_id,
         nonce = excluded.nonce, ciphertext = excluded.ciphertext, seq = excluded.seq
       WHERE (excluded.updated_at, excluded.device_id) > (records.updated_at, records.device_id)`,
    )
    .bind(JSON.stringify(rows))
    .run();
  return { accepted: result.meta.changes };
}

interface PullResponse {
  records: (WireRecord & { seq: number })[];
  /** Pass as `since` next time. */
  next: number;
  /** Whether more records follow. */
  more: boolean;
}

async function pull(db: D1Database, params: URLSearchParams): Promise<PullResponse> {
  const since = Number(params.get("since") ?? "0");
  const limit = Number(params.get("limit") ?? String(MAX_PULL));
  if (!Number.isSafeInteger(since) || since < 0) throw new HttpError(400, "invalid since");
  if (!Number.isSafeInteger(limit) || limit < 1 || limit > MAX_PULL) {
    throw new HttpError(400, `limit must be 1-${MAX_PULL}`);
  }
  const { results } = await db
    .prepare(
      `SELECT id, kind, updated_at, deleted, device_id, nonce, ciphertext, seq
       FROM records WHERE seq > ?1 ORDER BY seq LIMIT ?2`,
    )
    .bind(since, limit + 1)
    .all<Omit<WireRecord, "deleted"> & { deleted: number; seq: number }>();
  const more = results.length > limit;
  const page = results.slice(0, limit).map((r) => ({ ...r, deleted: r.deleted !== 0 }));
  return { records: page, next: page.at(-1)?.seq ?? since, more };
}

// ---- responses ----

function json(value: unknown): Response {
  return Response.json(value, { headers: { "Cache-Control": "no-store" } });
}

function error(status: number, message: string): Response {
  return Response.json({ error: message }, { status, headers: { "Cache-Control": "no-store" } });
}
