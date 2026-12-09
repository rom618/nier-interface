import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { PoolFamily, PoolStats } from "../api/types";
import { PoolPage } from "./Stats";

const day0 = Date.UTC(2026, 11, 3);
const family = (name: string, week_pct: number, week_eur: number): PoolFamily => ({
  name,
  today_pct: 14.84,
  today_eur: 2,
  week_pct,
  week_eur,
  days: [0, 0, 0, 0, 0, 10, 14.84].map((account_pct, i) => ({ ts: day0 + i * 86_400_000, account_pct, eur: account_pct / 4 })),
  serving: 2,
  total: 3,
  on_credits: 0,
  banked: 0,
  caps: [],
  forecast: null,
  status: "green",
  why: null,
});

const pool = (pending: boolean): PoolStats => ({
  families: [family("claude", 24.84, 6.21), family("codex", 3, 1)],
  week_start_ms: day0 + 5 * 86_400_000,
  pending,
  topics: [
    { family: "claude", name: "roberta", account_pct: 9.84, eur: 4, warm_eur: 0.38, conversations: 2, models: pending ? null : [{ model: "opus", account_pct: 7, eur: 3 }, { model: "haiku", account_pct: 2.84, eur: 1 }] },
    { family: "codex", name: "kuro", account_pct: 3, eur: 1, warm_eur: 0, conversations: 1, models: [{ model: "gpt-6.2-sol", account_pct: 3, eur: 1 }] },
  ],
  day_topics: [{ family: "claude", ts: day0 + 6 * 86_400_000, name: "roberta", account_pct: 9.84, eur: 4 }],
});

const html = (p: PoolStats) => renderToStaticMarkup(createElement(PoolPage, { pool: p }));

describe("pool Stats page", () => {
  it("shows the first family's topics with model bars, outside and total, one decimal everywhere", () => {
    const out = html(pool(false));
    expect(out).toContain("Today 14.8%");
    expect(out).toContain("Claude, since Monday, 2 conversations");
    expect(out).toContain(">roberta<");
    expect(out).not.toContain(">kuro<");
    expect(out).not.toContain("All engines");
    expect(out).toMatch(/aria-label="Opus 7\.0%, 3\.00 €; Haiku 2\.8%, 1\.00 €"/);
    expect(out).toMatch(/id="modelLegend".*>Opus<.*>Haiku</);
    expect(out).toMatch(/id="outsideNier".*<span class="num">15\.0<\/span><span class="eur">2\.21<\/span>/);
    expect(out).toMatch(/class="srow total".*<span class="num">24\.8<\/span><span class="eur">6\.21<\/span>/);
  });

  it("lists each day's topics and the rest outside Nier", () => {
    const out = html(pool(false));
    expect(out).toMatch(/class="srow dtopics".*roberta 9\.8%.*Outside Nier 5\.0%/);
    expect(out.match(/class="srow dtopics"/g)).toHaveLength(2);
    expect(out).toMatch(/<span class="dout"[^>]*>Outside Nier 10\.0%</);
  });

  it("draws plain bars while the model split is still being read", () => {
    const out = html(pool(true));
    expect(out).not.toContain("modelLegend");
    expect(out).not.toContain("Opus 7.0%");
    expect(out).toContain(">roberta<");
  });
});
