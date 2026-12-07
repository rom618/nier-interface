import type { ReaderRefresh, ReaderRepo } from "../api/types";

export interface PageRef {
  repo: string;
  path: string;
}

export const BRIQUES_INTRO = "Briques installed on this machine by the concierge";

export function normalizePath(path: string): string | null {
  const out: string[] = [];
  for (const part of path.split("/")) {
    if (part === "" || part === ".") continue;
    if (part === "..") {
      if (!out.length) return null;
      out.pop();
    } else out.push(part);
  }
  return out.length ? out.join("/") : null;
}

export type LinkTarget = { kind: "page"; path: string } | { kind: "external"; href: string } | null;

export function resolveLink(from: string, href: string): LinkTarget {
  const h = href.trim();
  if (!h || h.startsWith("#")) return null;
  if (/^(https?:\/\/|mailto:)/i.test(h)) return { kind: "external", href: h };
  if (/^[a-z][a-z0-9+.-]*:/i.test(h) || h.startsWith("/") || h.startsWith("\\") || h.startsWith("//")) return null;
  let target = h;
  const cut = target.search(/[?#]/);
  if (cut >= 0) target = target.slice(0, cut);
  if (!target) return null;
  try {
    target = decodeURIComponent(target);
  } catch {
    return null;
  }
  if (target.includes("\\")) return null;
  const dir = from.includes("/") ? from.slice(0, from.lastIndexOf("/")) : "";
  const path = normalizePath(dir ? `${dir}/${target}` : target);
  if (!path || !path.endsWith(".md") || path.split("/").some((p) => p.startsWith("."))) return null;
  return { kind: "page", path };
}

export function parseDocPage(docPage: string, repos: readonly ReaderRepo[]): PageRef | null {
  const i = docPage.indexOf("/");
  if (i <= 0) return null;
  const repo = docPage.slice(0, i);
  const path = docPage.slice(i + 1);
  if (!repos.some((r) => r.name === repo) || !path.endsWith(".md") || normalizePath(path) !== path) return null;
  return { repo, path };
}

export function askDraft(repo: string, path: string, kind: ReaderRepo["kind"] | undefined): string {
  if (kind === "briques") {
    const i = path.indexOf("/");
    return `Propose a change to the brique ${path.slice(0, i)} (${path.slice(i + 1)}) through the conciergerie: `;
  }
  return `Please change \`${repo}/${path}\`: `;
}

export function refreshNote(kind: ReaderRepo["kind"] | undefined, out: ReaderRefresh): string {
  if (kind === "briques") return "Reloaded";
  if (!out.ok) return `Could not update: ${out.outcome}`;
  return out.outcome.includes("up to date") ? "Already up to date" : "Updated";
}

export function hasHeading(text: string): boolean {
  return /^# \S/m.test(text);
}

export function shortTag(text: string, max = 40): string {
  const first = text.split(" ; ")[0].trim();
  return first.length <= max ? first : `${first.slice(0, max - 1).trimEnd()}…`;
}

export function parentPage(path: string): string | null {
  const i = path.lastIndexOf("/");
  return i < 0 ? null : path.slice(0, i);
}

export function statusTone(status: string | null | undefined): "ok" | "muted" | "none" {
  if (status === "active") return "ok";
  if (status === "dormant" || status === "done") return "muted";
  return "none";
}

export function commitAge(ms: number, now: number): string {
  const min = Math.max(0, Math.floor((now - ms) / 60000));
  if (min < 60) return `${Math.max(min, 1)} min ago`;
  const h = Math.floor(min / 60);
  if (h < 48) return `${h} h ago`;
  return `${Math.floor(h / 24)} d ago`;
}
