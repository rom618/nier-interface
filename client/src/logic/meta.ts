import type { Ms, WorkerMeta } from "../api/types";

export const EFFORTS = ["low", "medium", "high", "xhigh", "max"];
export const MODELS = ["opus", "sonnet", "haiku", "fable"];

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
  const model = shortModel(meta?.model_id || meta?.model_name || modelFallback);
  const effort = meta?.effort || effortFallback || "";
  if (!model && !effort) return null;
  return { model, effort, pct: meta ? Math.round(meta.ctx_pct) : null };
}

export const toMs = (t: Ms): number => (t < 1e11 ? t * 1000 : t);

export function cacheLine(meta: WorkerMeta, now: number): string {
  if (!meta.cache_warm) return "cache cold";
  if (!meta.cache_expires_at) return "cache warm";
  const left = Math.max(0, Math.round((toMs(meta.cache_expires_at) - now) / 60000));
  return left > 0 ? `cache warm, ${left} min left` : "cache warm";
}

export function modelMatches(meta: WorkerMeta | undefined, topicModel: string | null | undefined, option: string | null): boolean {
  if (option === null) return !topicModel;
  const cur = topicModel ?? shortModel(meta?.model_id);
  return shortModel(cur) === option;
}

export function appliesNote(applies: string): string {
  if (applies === "after_turn") return "applies after this turn";
  if (applies === "next_start") return "applies at the next start";
  return "";
}
