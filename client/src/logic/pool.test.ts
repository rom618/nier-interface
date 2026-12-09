import { describe, expect, it } from "vitest";
import type { PoolFamily } from "../api/types";
import { accountTipRows } from "../components/UsageMeter";
import { capsLine, familyFor, forecastText, last7Pct, pct1, poolLine, poolTipRows } from "./pool";

const family = (over: Partial<PoolFamily> = {}): PoolFamily => ({
  name: "claude",
  today_pct: 38.4,
  today_eur: 4.1,
  week_pct: 27.9,
  week_eur: 3.1,
  days: [13.6, 5.8, 4.6, 0, 0, 13.1, 14.8].map((account_pct, i) => ({ ts: Date.UTC(2026, 11, 2 + i), account_pct, eur: account_pct / 10 })),
  serving: 5,
  total: 7,
  on_credits: 0,
  banked: 2,
  caps: [],
  forecast: { left_accounts: 3.9, dry_at: null, shortfall_pct: 0, holds_with_banked: false, next_week_needed: 7.6, next_week_have: 5.5 },
  status: "green",
  why: null,
  ...over,
});

describe("pool usage", () => {
  it("picks the family of the open topic's engine, else the first one", () => {
    const list = [family(), family({ name: "codex" })];
    expect(familyFor(list, "codex")?.name).toBe("codex");
    expect(familyFor(list, "claude-code")?.name).toBe("claude");
    expect(familyFor(list, "pi")?.name).toBe("claude");
    expect(familyFor(list, null)?.name).toBe("claude");
    expect(familyFor([], "codex")).toBeUndefined();
  });

  it("says the week in percent of an account and sums the last 7 days apart", () => {
    expect(pct1(27.9)).toBe("27.9%");
    expect(pct1(4)).toBe("4.0%");
    expect(last7Pct(family())).toBeCloseTo(51.9);
  });

  it("words the tooltip in plain lines", () => {
    expect(poolTipRows(family()).map((r) => `${r.b}: ${r.em}`)).toEqual([
      "Today: 38% of an account · 4.10 € HT",
      "This week (since Monday): 27.9% of an account · 3.10 € HT",
      "Last 7 days: 51.9%",
      "Pool: 5 of 7 accounts serving · lasts until reset",
      "Your caps: none",
    ]);
  });

  it("names a dry date and each cap", () => {
    const dry = Date.UTC(2026, 11, 9, 13, 0);
    expect(poolLine(family({ forecast: { ...family().forecast!, dry_at: dry } }))).toMatch(/^5 of 7 accounts serving · runs dry around /);
    expect(capsLine(family({ caps: [{ name: "weekly", used_pct: 92.4, resets_at: null }, { name: "", used_pct: 10, resets_at: dry }] }))).toMatch(/^weekly 92% used · 10% used, resets /);
  });

  it("explains the forecast", () => {
    expect(forecastText(family())).toBe("About 3.9 accounts of this week are left, enough until the reset. Next week needs 7.6 accounts, 5.5 are planned.");
    expect(forecastText(family({ forecast: null }))).toBe("No forecast for this pool.");
    expect(forecastText(family({ forecast: { left_accounts: 0, dry_at: Date.UTC(2026, 11, 9), shortfall_pct: 73.7, holds_with_banked: true, next_week_needed: null, next_week_have: null } }))).toMatch(/^About 0\.0 accounts of this week are left, the pool runs dry around .*, 74% of an account short thanks to banked resets\.$/);
  });

  it("keeps the account rows of the aether tooltip", () => {
    const rows = accountTipRows([{ name: "Rom", rows: [{ l: "5h", p: 62, r: "2h" }, { l: "month", p: 102, r: "4d" }] }]);
    expect(rows.map((r) => [r.b, r.em, r.span])).toEqual([
      ["5h", "62% used", "resets in 2h"],
      ["billing month", "102% of plan used", "renews in 4d"],
    ]);
  });
});
