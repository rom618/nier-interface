import type { Ms, WorkerMeta } from "../api/types";

export const EFFORTS = ["low", "medium", "high", "xhigh", "max"];
export const MODELS = ["opus", "sonnet", "haiku", "fable"];

const LATEST: Record<string, string> = { opus: "5.5", sonnet: "5.5", haiku: "5.5", fable: "5.2" };

export const OLDER_MODELS = ["claude-opus-5", "claude-opus-4-8", "claude-sonnet-5", "claude-sonnet-4-6", "claude-haiku-4-5", "claude-fable-5-1"];

export function modelLabel(id: string | null | undefined): string {
  if (!id) return "";
  const long = /\[1m\]$/i.test(id) ? " 1M" : "";
  const bare = id.replace(/\[1m\]$/i, "");
  const m = /(opus|sonnet|haiku|fable)(?:-(\d+))?(?:-(\d{1,2}))?(?:-\d{8})?$/i.exec(bare);
  if (!m) return bare.replace(/^claude-/, "");
  const fam = m[1].toLowerCase();
  const name = fam[0].toUpperCase() + fam.slice(1);
  const ver = m[2] ? (m[3] ? `${m[2]}.${m[3]}` : m[2]) : (LATEST[fam] ?? "");
  return `${name}${ver ? ` ${ver}` : ""}${long}`;
}

export function shortModel(id: string | null | undefined): string {
  if (!id) return "";
  const m = /(opus|sonnet|haiku|fable)/i.exec(id);
  if (m) return m[1].toLowerCase();
  return id.replace(/^claude-/, "").replace(/\[1m\]$/, "");
}

export type PctLevel = "ok" | "high";

export function pctLevel(pct: number): PctLevel {
  return pct >= 80 ? "high" : "ok";
}

export interface ChipView {
  model: string;
  effort: string;
  pct: number | null;
}

export function chipView(meta: WorkerMeta | undefined, modelFallback: string | null | undefined, effortFallback: string | null | undefined): ChipView | null {
  const model = modelLabel(meta?.model_id || meta?.model_name || modelFallback);
  const effort = (meta?.source === "estimate" ? effortFallback || meta.effort : meta?.effort || effortFallback) || "";
  if (!model && !effort) return null;
  return { model, effort, pct: meta ? Math.round(meta.ctx_pct) : null };
}

export const toMs = (t: Ms): number => (t < 1e11 ? t * 1000 : t);

export const clock = (ms: number): string => {
  const d = new Date(ms);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
};

export interface CacheLife {
  left: number;
  keptUntil: number | null;
}

export function cacheLife(meta: WorkerMeta | undefined, now: number): CacheLife | null | undefined {
  if (!meta || meta.cache_until == null) return undefined;
  const until = toMs(meta.cache_until);
  if (until <= now) return null;
  const kept = meta.warm_until == null ? until : toMs(meta.warm_until);
  return { left: Math.max(1, Math.round((until - now) / 60000)), keptUntil: kept - until >= 60000 ? kept : null };
}

export function keptNote(life: CacheLife): string {
  return life.keptUntil ? `, Nier keeps it warm until ${clock(life.keptUntil)}` : "";
}

export function keptShort(life: CacheLife): string {
  return life.keptUntil ? ` (kept to ${clock(life.keptUntil)})` : "";
}

export function cacheLine(meta: WorkerMeta, now: number): string {
  const life = cacheLife(meta, now);
  if (life === null) return "cache cold";
  if (life) return `cache warm, ${life.left} min left${keptNote(life)}`;
  if (!meta.cache_warm) return "cache cold";
  if (!meta.cache_expires_at) return "cache warm";
  const left = Math.max(0, Math.round((toMs(meta.cache_expires_at) - now) / 60000));
  return left > 0 ? `cache warm, ${left} min left` : "cache warm";
}

export function modelMatches(topicModel: string | null | undefined, option: string | null): boolean {
  return option === null ? !topicModel : topicModel === option;
}

export function appliesNote(applies: string): string {
  if (applies === "after_turn") return "applies after this turn";
  if (applies === "next_start") return "applies at the next start";
  return "";
}
