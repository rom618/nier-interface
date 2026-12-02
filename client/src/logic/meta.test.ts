import { describe, expect, it } from "vitest";
import type { WorkerMeta } from "../api/types";
import { appliesNote, cacheLine, chipView, clock, pctLevel, shortModel } from "./meta";

const T = 1_800_000_000_000;
const meta: WorkerMeta = { model_id: "claude-opus-4-7[1m]", model_name: "Opus 4.7", effort: "medium", ctx_used: 68000, ctx_size: 200000, ctx_pct: 34, cache_warm: true, cache_expires_at: T + 4 * 60000, source: "status" };

describe("meta", () => {
  it("UC-model-3: shortModel names the family of any model id", () => {
    expect(shortModel("claude-opus-4-7[1m]")).toBe("opus");
    expect(shortModel("claude-haiku-4-5")).toBe("haiku");
    expect(shortModel("claude-foo-1")).toBe("foo-1");
    expect(shortModel(null)).toBe("");
  });

  it("UC-model-3: the percentage turns amber at 80 or more", () => {
    expect(pctLevel(79)).toBe("ok");
    expect(pctLevel(80)).toBe("high");
    expect(pctLevel(100)).toBe("high");
  });

  it("UC-model-3: the chip shows model, effort and context, falling back to the topic settings before a status arrives", () => {
    expect(chipView(meta, null, null)).toEqual({ model: "opus", effort: "medium", pct: 34 });
    expect(chipView(undefined, "sonnet", "high")).toEqual({ model: "sonnet", effort: "high", pct: null });
    expect(chipView(undefined, null, null)).toBeNull();
  });

  it("UC-context-1: the cache line says warm with minutes left, or cold", () => {
    expect(cacheLine(meta, T)).toBe("cache warm, 4 min left");
    expect(cacheLine({ ...meta, cache_warm: false }, 0)).toBe("cache cold");
    expect(cacheLine({ ...meta, cache_expires_at: null }, 0)).toBe("cache warm");
    expect(cacheLine({ ...meta, cache_expires_at: T / 1000 + 240 }, T)).toBe("cache warm, 4 min left");
  });

  it("UC-context-2: the cache line follows Nier's cache times and says how long Nier keeps it warm", () => {
    const kept = T + 3 * 3600000;
    expect(cacheLine({ ...meta, cache_until: T + 40 * 60000, warm_until: kept }, T)).toBe(`cache warm, 40 min left, Nier keeps it warm until ${clock(kept)}`);
    expect(cacheLine({ ...meta, cache_until: T + 40 * 60000, warm_until: T + 40 * 60000 }, T)).toBe("cache warm, 40 min left");
    expect(cacheLine({ ...meta, cache_until: T - 1000, warm_until: kept }, T)).toBe("cache cold");
  });

  it("UC-model-2: a change that waits for the turn says so", () => {
    expect(appliesNote("after_turn")).toBe("applies after this turn");
    expect(appliesNote("now")).toBe("");
  });
});
