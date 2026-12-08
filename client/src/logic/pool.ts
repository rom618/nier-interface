import type { PoolCap, PoolFamily } from "../api/types";

export const FAMILY_OF_ENGINE: Record<string, string> = { "claude-code": "claude", codex: "codex" };

export function familyFor(families: PoolFamily[], engine: string | null | undefined): PoolFamily | undefined {
  const name = engine ? FAMILY_OF_ENGINE[engine] : undefined;
  return families.find((f) => f.name === name) ?? families[0];
}

export const familyLabel = (name: string) => name.charAt(0).toUpperCase() + name.slice(1);

export const pct = (p: number) => `${Math.round(p)}%`;

export const eurHt = (x: number) => `${x.toFixed(2)} € HT`;

export const pct1 = (p: number) => `${p.toFixed(1)}%`;

export const last7Pct = (f: PoolFamily) => f.days.reduce((s, d) => s + d.account_pct, 0);

function dayTime(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { weekday: "short", hour: "2-digit", minute: "2-digit" });
}

function day(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { weekday: "short", day: "numeric", month: "short" });
}

export function poolLine(f: PoolFamily): string {
  const lasts = f.forecast?.dry_at ? `runs dry around ${dayTime(f.forecast.dry_at)}` : "lasts until reset";
  return `${f.serving} of ${f.total} accounts serving · ${lasts}`;
}

export function capText(c: PoolCap): string {
  return `${c.name ? `${c.name} ` : ""}${pct(c.used_pct)} used${c.resets_at ? `, resets ${day(c.resets_at)}` : ""}`;
}

export function capsLine(f: PoolFamily): string {
  return f.caps.length ? f.caps.map(capText).join(" · ") : "none";
}

export interface TipRow {
  key: string;
  b: string;
  em: string;
  span: string;
}

export function poolTipRows(f: PoolFamily): TipRow[] {
  return [
    { key: "today", b: "Today", em: `${pct(f.today_pct)} of an account · ${eurHt(f.today_eur)}`, span: "" },
    { key: "week", b: "This week (since Monday)", em: `${pct1(f.week_pct)} of an account · ${eurHt(f.week_eur)}`, span: "" },
    { key: "last7", b: "Last 7 days", em: pct1(last7Pct(f)), span: "" },
    { key: "pool", b: "Pool", em: poolLine(f), span: "" },
    { key: "caps", b: "Your caps", em: capsLine(f), span: "" },
  ];
}

export function forecastText(f: PoolFamily): string {
  const fc = f.forecast;
  if (!fc) return "No forecast for this pool.";
  const left = `About ${fc.left_accounts.toFixed(1)} accounts of this week are left`;
  const dry = fc.dry_at ? `, the pool runs dry around ${dayTime(fc.dry_at)}${fc.shortfall_pct ? `, ${pct(fc.shortfall_pct)} of an account short` : ""}` : ", enough until the reset";
  const banked = fc.holds_with_banked ? " thanks to banked resets" : "";
  const next = fc.next_week_needed !== null && fc.next_week_have !== null ? ` Next week needs ${fc.next_week_needed.toFixed(1)} accounts, ${fc.next_week_have.toFixed(1)} are planned.` : "";
  return `${left}${dry}${banked}.${next}`;
}
