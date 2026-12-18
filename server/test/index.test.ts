import { env, exports } from "cloudflare:workers";
import { beforeEach, describe, expect, it } from "vitest";
import type { WireRecord } from "../src/index";

const TOKEN = "test-token-0123456789abcdef0123456789";

function call(method: string, path: string, body?: unknown, token = TOKEN) {
  return exports.default.fetch(`https://sync.example${path}`, {
    method,
    headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
}

function record(n: number, updated: string, over: Partial<WireRecord> = {}): WireRecord {
  return {
    id: `0193abcd-0000-7000-8000-${n.toString(16).padStart(12, "0")}`,
    kind: "task",
    updated_at: `${updated.padStart(16, "0")}-00000000`,
    deleted: false,
    device_id: "device-a",
    nonce: "A".repeat(32),
    ciphertext: btoa(`secret ${n} @${updated}`),
    ...over,
  };
}

async function pullAll(since = 0) {
  const res = await call("GET", `/v1/pull?since=${since}&limit=500`);
  expect(res.status).toBe(200);
  return (await res.json()) as { records: (WireRecord & { seq: number })[]; next: number; more: boolean };
}

beforeEach(async () => {
  await env.DB.exec("DELETE FROM records; DELETE FROM meta;");
});

describe("auth", () => {
  it("rejects a missing or wrong token", async () => {
    expect((await call("GET", "/v1/meta", undefined, "")).status).toBe(401);
    expect((await call("GET", "/v1/meta", undefined, `${TOKEN}x`)).status).toBe(401);
    expect((await call("GET", "/v1/meta")).status).toBe(200);
  });

  it("unknown routes are 404 after auth", async () => {
    expect((await call("GET", "/v1/nope")).status).toBe(404);
    expect((await call("GET", "/v1/nope", undefined, "bad")).status).toBe(401);
  });
});

describe("meta", () => {
  it("is set once by the first device", async () => {
    expect(await (await call("GET", "/v1/meta")).json()).toEqual({
      kdf_salt: null,
      kdf: null,
      key_check: null,
    });
    const first = { kdf_salt: "c2FsdA==", kdf: "argon2id;m=65536;t=3;p=1", key_check: "a2M=" };
    expect(await (await call("POST", "/v1/meta", first)).json()).toEqual(first);
    const second = { kdf_salt: "b3RoZXI=", kdf: "argon2id;m=8;t=1;p=1", key_check: "eA==" };
    expect(await (await call("POST", "/v1/meta", second)).json()).toEqual(first);
    expect((await call("POST", "/v1/meta", { kdf_salt: "x" })).status).toBe(400);
  });
});

describe("push and pull", () => {
  it("stores records and returns them in sequence order", async () => {
    const res = await call("POST", "/v1/push", { records: [record(1, "10"), record(2, "11")] });
    expect(await res.json()).toEqual({ accepted: 2 });
    const page = await pullAll();
    expect(page.records.map((r) => r.id)).toEqual([record(1, "10").id, record(2, "11").id]);
    expect(page.records[0]).toMatchObject({ ...record(1, "10"), seq: 1 });
    expect(page.more).toBe(false);
    expect(page.next).toBe(2);
    expect((await pullAll(page.next)).records).toEqual([]);
  });

  it("keeps the newer version (last writer wins) and moves it to the end", async () => {
    await call("POST", "/v1/push", { records: [record(1, "20"), record(2, "21")] });
    const older = await call("POST", "/v1/push", { records: [record(1, "19", { ciphertext: "b2xk" })] });
    expect(await older.json()).toEqual({ accepted: 0 });
    const newer = await call("POST", "/v1/push", {
      records: [record(1, "22", { ciphertext: "bmV3", deleted: true })],
    });
    expect(await newer.json()).toEqual({ accepted: 1 });
    const page = await pullAll();
    expect(page.records.map((r) => [r.id, r.ciphertext, r.deleted])).toEqual([
      [record(2, "21").id, record(2, "21").ciphertext, false],
      [record(1, "22").id, "bmV3", true],
    ]);
    expect((await pullAll(2)).records.map((r) => r.ciphertext)).toEqual(["bmV3"]);
  });

  it("breaks ties on the device id", async () => {
    await call("POST", "/v1/push", { records: [record(1, "30", { device_id: "b" })] });
    const lower = await call("POST", "/v1/push", { records: [record(1, "30", { device_id: "a" })] });
    expect(await lower.json()).toEqual({ accepted: 0 });
    const higher = await call("POST", "/v1/push", { records: [record(1, "30", { device_id: "c" })] });
    expect(await higher.json()).toEqual({ accepted: 1 });
  });

  it("pages with limit", async () => {
    const records = Array.from({ length: 5 }, (_, i) => record(i + 1, String(40 + i)));
    await call("POST", "/v1/push", { records });
    const res = await call("GET", "/v1/pull?since=0&limit=2");
    const page = (await res.json()) as { records: WireRecord[]; next: number; more: boolean };
    expect(page.records.length).toBe(2);
    expect(page.more).toBe(true);
    const rest = await pullAll(page.next);
    expect(rest.records.length).toBe(3);
  });

  it("a large import in many pushes comes back whole, page by page", async () => {
    // Like a timetable: hundreds of events, sent 200 at a time.
    const n = 750;
    const all = Array.from({ length: n }, (_, i) =>
      record(i + 1, String(1_000 + i), { kind: "event", ciphertext: btoa("x".repeat(400) + i) }),
    );
    for (let i = 0; i < n; i += 200) {
      const res = await call("POST", "/v1/push", { records: all.slice(i, i + 200) });
      expect(res.status).toBe(200);
    }
    const seen = new Set<string>();
    let since = 0;
    for (let round = 0; round < 10; round++) {
      const page = await pullAll(since);
      for (const r of page.records) seen.add(r.id);
      if (!page.more) break;
      since = page.next;
    }
    expect(seen.size).toBe(n);
  });

  it("rejects malformed records and requests", async () => {
    for (const bad of [
      record(1, "1", { id: "not-a-uuid" }),
      record(1, "1", { kind: "secret" }),
      record(1, "1", { updated_at: "123" }),
      record(1, "1", { nonce: "short" }),
      record(1, "1", { ciphertext: "" }),
      record(1, "1", { device_id: "has space" }),
    ]) {
      expect((await call("POST", "/v1/push", { records: [bad] })).status).toBe(400);
    }
    const tooMany = Array.from({ length: 201 }, (_, i) => record(i + 1, "1"));
    expect((await call("POST", "/v1/push", { records: tooMany })).status).toBe(400);
    expect((await call("GET", "/v1/pull?limit=501")).status).toBe(400);
    expect((await call("GET", "/v1/pull?since=-1")).status).toBe(400);
    expect((await pullAll()).records).toEqual([]);
  });
});
