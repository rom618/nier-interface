import { previewKind } from "./files";
import { topicPath } from "./markdown";

const CANDIDATE = /@?(?:\/[\w.@+-]+)*[\w.@+-]*\/[\w.@+-]+\.(?:png|jpe?g|gif|webp|svg|bmp|avif)\b/gi;

export function imagePaths(text: string, folder: string | null): string[] {
  const out: string[] = [];
  for (const m of text.matchAll(CANDIDATE)) {
    const raw = m[0].startsWith("@") ? m[0].slice(1) : m[0];
    const p = topicPath(raw, folder);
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
