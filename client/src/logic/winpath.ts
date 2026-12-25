import type { Areas } from "./markdown";

const DRIVE = /^[A-Za-z]:[\\/]/;
const HOME = /^~[\\/]/;
const SEP = "[\\\\/]";
const TAIL = `(?:${SEP}[\\w.@+-]+)+`;

export const onWindows = (folder: string): boolean => DRIVE.test(folder);

const slashed = (p: string): string => p.replace(/\\/g, "/").replace(/^\/([A-Za-z])(?=\/)/, "$1:");

function under(p: string, base: string | undefined): string | null {
  if (!base) return null;
  const b = `${slashed(base).replace(/\/+$/, "")}/`;
  return p.toLowerCase().startsWith(b.toLowerCase()) ? p.slice(b.length) : null;
}

export function windowsRelative(raw: string, areas: Areas): string | null {
  let p = raw.trim();
  if (HOME.test(p)) {
    if (!areas.home) return null;
    p = `${areas.home}${p.slice(1)}`;
  }
  p = slashed(p);
  if (p.startsWith("./")) return null;
  if (!p.startsWith("/") && !DRIVE.test(p)) return p;
  const inFolder = under(p, areas.folder);
  if (inFolder !== null) return inFolder;
  const inScratch = under(p, areas.scratch);
  if (inScratch === null) return null;
  return inScratch.startsWith("out/") ? `scratch-out/${inScratch.slice(4)}` : inScratch;
}

const anyCase = (s: string): string =>
  [...s].map((c) => (c.toLowerCase() !== c.toUpperCase() ? `[${c.toLowerCase()}${c.toUpperCase()}]` : c.replace(/[.*+?^${}()|[\]\\]/, "\\$&"))).join("");

// the topic folders are matched literally: a user name may hold spaces or accents
function basePattern(base: string): string {
  const [drive, ...rest] = slashed(base).split("/").filter(Boolean);
  const letter = anyCase(drive.slice(0, 1));
  return [`(?:${letter}:|/${letter})`, ...rest.map(anyCase)].join(SEP);
}

const basesPattern = (areas: Areas): string =>
  `(?:${[...[areas.folder, areas.scratch].filter((b): b is string => !!b && DRIVE.test(b)).map(basePattern), "~"].join("|")})`;

export function windowsPathPattern(areas: Areas, topicDirs: string[]): string {
  return [`${basesPattern(areas)}${TAIL}`, `(?:${topicDirs.join("|")})${TAIL}`, "(?:/[\\w.@+-]+)+"].join("|");
}

export const windowsImagePattern = (areas: Areas, extensions: string): RegExp =>
  new RegExp(`@?(?:${basesPattern(areas)}|[\\w.@+-]*)${TAIL}\\.(?:${extensions})\\b`, "gi");
