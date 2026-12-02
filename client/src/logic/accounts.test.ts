import { describe, expect, it } from "vitest";
import type { WorkerMeta } from "../api/types";
import { accountMark, accountsFromRows, routesFromRows } from "./accounts";
import { clock } from "./meta";

describe("accounts", () => {
  it("maps each thread to the account that serves it, null when unknown", () => {
    const acc = accountsFromRows([{ thread_id: 10, account: null }, { thread_id: 11, account: "Rom Ciel" }, { thread_id: 12 }]);
    expect(acc[11]).toBe("Rom Ciel");
    expect(acc[10]).toBeNull();
    expect(acc[12]).toBeNull();
  });

  it("maps the next account and reason per thread", () => {
    const r = routesFromRows([{ thread_id: 1, next: "Rom", reason: "current_limited" }, { thread_id: 2 }]);
    expect(r[1]).toEqual({ next: "Rom", reason: "current_limited" });
    expect(r[2]).toEqual({ next: null, reason: null });
  });
});

const T = 1_800_000_000_000;
const meta = (over: Partial<WorkerMeta> = {}): WorkerMeta => ({
  model_id: "claude-opus-4-7",
  model_name: "Opus",
  effort: "medium",
  ctx_used: 1,
  ctx_size: 2,
  ctx_pct: 1,
  cache_warm: true,
  cache_expires_at: T + 4 * 60000,
  source: "status",
  ...over,
});

describe("accountMark", () => {
  it("names the time Nier keeps the cache warm, and drops the frame once the real cache time passed", () => {
    const kept = T + 4 * 3600000;
    const m = accountMark("Rom", undefined, meta({ cache_until: T + 30 * 60000, warm_until: kept }), "warm", T);
    expect(m.frameTip).toBe(`cache warm on Rom, about 30 min left, Nier keeps it warm until ${clock(kept)}`);
    expect(accountMark("Rom", undefined, meta({ cache_until: T - 60000, warm_until: kept }), "working", T).framed).toBeNull();
  });

  it("frames the current account while the cache is warm and says how long is left", () => {
    const m = accountMark("Rom Ciel", undefined, meta(), "warm", T);
    expect(m.framed).toBe("Rom Ciel");
    expect(m.frameTip).toBe("cache warm on Rom Ciel, about 4 min left");
  });

  it("frames nothing when the cache is cold, the meta is missing or no account is known", () => {
    expect(accountMark("Rom", undefined, meta({ cache_warm: false }), "warm", T).framed).toBeNull();
    expect(accountMark("Rom", undefined, undefined, "warm", T).framed).toBeNull();
    expect(accountMark(null, undefined, meta(), "warm", T).framed).toBeNull();
  });

  it("a worker that is not running is warm only while the expiry is in the future", () => {
    expect(accountMark("Rom", undefined, meta(), "cold", T).framed).toBe("Rom");
    expect(accountMark("Rom", undefined, meta(), undefined, T + 5 * 60000).framed).toBeNull();
    expect(accountMark("Rom", undefined, meta({ cache_expires_at: null }), "dead", T).framed).toBeNull();
    expect(accountMark("Rom", undefined, meta({ cache_expires_at: null }), "working", T).frameTip).toBe("cache warm on Rom");
  });

  it("reads an expiry given in seconds", () => {
    expect(accountMark("Rom", undefined, meta({ cache_expires_at: T / 1000 + 120 }), "warm", T).frameTip).toBe("cache warm on Rom, about 2 min left");
  });

  it("marks the next account only when it differs from the current one", () => {
    expect(accountMark("Rom", { next: "Rom", reason: "sticky" }, meta(), "warm", T).next).toBeNull();
    expect(accountMark("Rom", { next: null, reason: "no_account" }, meta(), "warm", T).next).toBeNull();
    expect(accountMark(null, { next: "Rom", reason: "new_session" }, meta(), "warm", T).next).toBeNull();
    const limited = accountMark("Rom Ciel", { next: "Rom", reason: "current_limited" }, meta(), "warm", T);
    expect(limited.next).toBe("Rom");
    expect(limited.nextTip).toBe("Rom Ciel is at its limit: next message goes to Rom, cache starts cold");
    expect(accountMark("Rom", { next: "Rom Ciel", reason: "sticky_expired" }, undefined, undefined, T).nextTip).toBe("idle over an hour: next message goes to Rom Ciel, cache starts cold");
  });

  it("a cold conversation can still show the next account", () => {
    const m = accountMark("Rom Ciel", { next: "Rom", reason: "current_limited" }, meta({ cache_warm: false }), "warm", T);
    expect(m.framed).toBeNull();
    expect(m.next).toBe("Rom");
  });
});
