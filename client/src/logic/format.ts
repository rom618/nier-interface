const two = (n: number) => String(n).padStart(2, "0");

export function dur(seconds: number, underAnHour: (s: number) => string): string {
  const s = Math.floor(Math.max(0, seconds));
  if (s < 3600) return underAnHour(s);
  const m = Math.floor(s / 60);
  const h = Math.floor(m / 60);
  const d = Math.floor(h / 24);
  return d ? `${d}d ${h % 24}h ${two(m % 60)}m` : `${h}h ${two(m % 60)}m`;
}

export function fmt(s: number): string {
  return dur(s, (r) => `${Math.floor(r / 60)}m ${two(r % 60)}s`);
}

export function fmtS(s: number): string {
  return dur(s, (r) => (r < 60 ? `${r}s` : `${Math.floor(r / 60)}m ${r % 60}s`));
}

export function minutesLeft(minutes: number): string {
  return `${dur(minutes * 60, () => `${minutes} min`)} left`;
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
  return dur(minutes * 60, (s) => `${Math.floor(s / 60)}m`);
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
