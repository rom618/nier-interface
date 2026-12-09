export function fmt(s: number): string {
  s = Math.floor(Math.max(0, s));
  const m = Math.floor(s / 60);
  const r = s % 60;
  return `${m}m ${r < 10 ? "0" : ""}${r}s`;
}

export function fmtS(s: number): string {
  s = Math.floor(Math.max(0, s));
  return s < 60 ? `${s}s` : `${Math.floor(s / 60)}m ${s % 60}s`;
}

export function tok(n: number): string {
  if (n < 1000) return String(Math.round(n));
  const k = Math.round(n / 100) / 10;
  if (k < 1000) return `${k.toFixed(1)}k`;
  const m = Math.round(n / 100000) / 10;
  return m < 1000 ? `${m.toFixed(1)}M` : `${(Math.round(n / 100000000) / 10).toFixed(1)}G`;
}

export function agentTokensTitle(a: { tokens: number; input_tokens: number; output_tokens: number; cache_read_tokens: number; cache_write_tokens: number }): string {
  return [
    `Context at last request: ${tok(a.tokens)}`,
    `Output total: ${tok(a.output_tokens)}`,
    `Cache read total: ${tok(a.cache_read_tokens)}`,
    `Cache write total: ${tok(a.cache_write_tokens)}`,
    `New input total: ${tok(a.input_tokens)}`,
  ].join("\n");
}

export function ageStr(minutes: number): string {
  if (minutes < 60) return `${Math.max(0, Math.floor(minutes))}m`;
  if (minutes < 1440) return `${Math.floor(minutes / 60)}h`;
  return `${Math.floor(minutes / 1440)}d`;
}

export function minutesSince(created: number, now: number): number {
  return Math.max(0, Math.floor((now - created) / 60000));
}

export type Scale = "good" | "mid" | "bad";

export function scale(p: number): Scale {
  return p >= 90 ? "bad" : p >= 60 ? "mid" : "good";
}

export function scaleVar(p: number): string {
  return p >= 90 ? "var(--danger)" : p >= 60 ? "var(--warn)" : "var(--ok)";
}
