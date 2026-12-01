export const DEFAULT_HTTP = "127.0.0.1:7340";

export function normalizeBase(raw: string | null | undefined): string {
  const t = (raw ?? "").trim().replace(/\/+$/, "");
  if (!t) return `http://${DEFAULT_HTTP}`;
  return /^https?:\/\//.test(t) ? t : `http://${t}`;
}
