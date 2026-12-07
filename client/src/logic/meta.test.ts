import { describe, expect, it } from "vitest";
import type { WorkerMeta } from "../api/types";
import { appliesNote, cacheLine, chipView, clock, modelLabel, modelMatches, pctLevel, shortModel } from "./meta";

const T = 1_800_000_000_000;
const meta: WorkerMeta = { model_id: "claude-opus-4-7[1m]", model_name: "Opus 4.7", effort: "medium", ctx_used: 68000, ctx_size: 200000, ctx_pct: 34, cache_warm: true, cache_expires_at: T + 4 * 60000, source: "status" };

describe("meta", () => {
  it("UC-model-3: shortModel names the family of any model id", () => {
    expect(shortModel("claude-opus-4-7[1m]")).toBe("opus");
    expect(shortModel("claude-haiku-4-5")).toBe("haiku");
    expect(shortModel("claude-foo-1")).toBe("foo-1");
    expect(shortModel(null)).toBe("");
  });

  it("UC-model-3: modelLabel names family and version, aliases name the latest", () => {
    expect(modelLabel("claude-opus-5-5")).toBe("Opus 5.5");
    expect(modelLabel("claude-opus-4-8")).toBe("Opus 4.8");
    expect(modelLabel("claude-opus-5")).toBe("Opus 5");
    expect(modelLabel("claude-sonnet-4-5-20250929")).toBe("Sonnet 4.5");
    expect(modelLabel("opus")).toBe("Opus 5.5");
    expect(modelLabel("fable")).toBe("Fable 5.2");
    expect(modelLabel("claude-foo-1")).toBe("foo-1");
    expect(modelLabel(null)).toBe("");
  });

  it("UC-model-3: only the topic's own model choice is checked", () => {
    expect(modelMatches(null, null)).toBe(true);
    expect(modelMatches(null, "opus")).toBe(false);
    expect(modelMatches("claude-opus-4-8", "claude-opus-4-8")).toBe(true);
    expect(modelMatches("claude-opus-4-8", "opus")).toBe(false);
  });

  it("UC-model-3: the percentage turns amber at 80 or more", () => {
    expect(pctLevel(79)).toBe("ok");
    expect(pctLevel(80)).toBe("high");
    expect(pctLevel(100)).toBe("high");
  });

  it("UC-model-3: the chip shows model, effort and context, falling back to the topic settings before a status arrives", () => {
    expect(chipView(meta, null, null)).toEqual({ model: "Opus 4.7 1M", effort: "medium", pct: 34 });
    expect(chipView(undefined, "sonnet", "high")).toEqual({ model: "Sonnet 5.5", effort: "high", pct: null });
    expect(chipView(undefined, null, null)).toBeNull();
    expect(chipView({ ...meta, source: "estimate", effort: "medium" }, "haiku", "high")).toEqual({ model: "Opus 4.7 1M", effort: "high", pct: 34 });
    expect(chipView({ ...meta, source: "estimate", effort: "medium" }, null, null)?.effort).toBe("medium");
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
