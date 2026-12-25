import { previewKind } from "./files";
import { type Areas, topicPath } from "./markdown";
import { onWindows, windowsImagePattern } from "./winpath";

const EXTENSIONS = "png|jpe?g|gif|webp|svg|bmp|avif";
const CANDIDATE = new RegExp(`@?(?:\\/[\\w.@+-]+)*[\\w.@+-]*\\/[\\w.@+-]+\\.(?:${EXTENSIONS})\\b`, "gi");
const candidates = (areas: Areas | null) => (areas && onWindows(areas.folder) ? windowsImagePattern(areas, EXTENSIONS) : CANDIDATE);

export type TextPart = { kind: "text"; text: string } | { kind: "image"; index: number; path: string };

export function splitImages(text: string, areas: Areas | null): TextPart[] {
  const paths = imagePaths(text, areas);
  if (!paths.length) return [{ kind: "text", text }];
  const out: TextPart[] = [];
  let last = 0;
  for (const m of text.matchAll(candidates(areas))) {
    const raw = m[0].startsWith("@") ? m[0].slice(1) : m[0];
    const p = topicPath(raw, areas);
    const index = p ? paths.indexOf(p) : -1;
    if (index < 0) continue;
    if (m.index! > last) out.push({ kind: "text", text: text.slice(last, m.index) });
    out.push({ kind: "image", index, path: p! });
    last = m.index! + m[0].length;
  }
  if (last < text.length) out.push({ kind: "text", text: text.slice(last) });
  return out;
}

export function imagePaths(text: string, areas: Areas | null): string[] {
  const out: string[] = [];
  for (const m of text.matchAll(candidates(areas))) {
    const raw = m[0].startsWith("@") ? m[0].slice(1) : m[0];
    const p = topicPath(raw, areas);
    if (p && previewKind(p) === "image" && !out.includes(p)) out.push(p);
  }
  return out;
}

export interface View {
  scale: number;
  x: number;
  y: number;
}

export function zoomAt(v: View, factor: number, px: number, py: number, min = 0.1, max = 12): View {
  const scale = Math.min(max, Math.max(min, v.scale * factor));
  const k = scale / v.scale;
  return { scale, x: px - (px - v.x) * k, y: py - (py - v.y) * k };
}

export function fitView(iw: number, ih: number, bw: number, bh: number): View {
  const scale = Math.min(1, bw / iw, bh / ih);
  return { scale, x: (bw - iw * scale) / 2, y: (bh - ih * scale) / 2 };
}
