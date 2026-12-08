import { validUploadName } from "./files";

const EXT: Record<string, string> = { "image/png": "png", "image/jpeg": "jpg", "image/gif": "gif", "image/webp": "webp", "image/bmp": "bmp", "image/avif": "avif" };

const pad = (n: number) => String(n).padStart(2, "0");

export function pastedName(mime: string, now: Date, attempt: number): string {
  const ext = EXT[mime] ?? "png";
  const stamp = `${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}-${pad(now.getHours())}${pad(now.getMinutes())}${pad(now.getSeconds())}`;
  return `pasted-${stamp}${attempt > 0 ? `-${attempt}` : ""}.${ext}`;
}

export function isGenericName(name: string): boolean {
  return !name || /^image\.(png|jpe?g|gif|webp)$/i.test(name);
}

export function attachmentName(file: { name: string; type: string }, now: Date, attempt: number): string | null {
  if (file.type.startsWith("image/") && isGenericName(file.name)) return pastedName(file.type, now, attempt);
  if (attempt > 0) {
    const dot = file.name.lastIndexOf(".");
    const name = dot > 0 ? `${file.name.slice(0, dot)}-${attempt}${file.name.slice(dot)}` : `${file.name}-${attempt}`;
    return validUploadName(name) ? name : null;
  }
  return validUploadName(file.name) ? file.name : null;
}

export async function clipboardImages(items: readonly Pick<ClipboardItem, "types" | "getType">[]): Promise<File[]> {
  const out: File[] = [];
  for (const it of items) {
    const type = it.types.find((t) => t.startsWith("image/"));
    if (type) out.push(new File([await it.getType(type)], "", { type }));
  }
  return out;
}

export function mentionText(names: string[]): string {
  return names.map((n) => `@in/${n}`).join(" ");
}

export function insertAt(value: string, pos: number, text: string): { value: string; caret: number } {
  const before = value.slice(0, pos);
  const after = value.slice(pos);
  const lead = before && !/\s$/.test(before) ? " " : "";
  const added = `${lead}${text} `;
  return { value: before + added + after, caret: before.length + added.length };
}

export type ImageLabels = Record<string, string>;

const LABEL = /\[Image #(\d+)\]/g;

export function isImageName(name: string): boolean {
  return /\.(png|jpe?g|gif|webp|bmp|avif|svg)$/i.test(name);
}

export function nextLabel(value: string, labels: ImageLabels): string {
  let n = 0;
  for (const m of value.matchAll(LABEL)) n = Math.max(n, Number(m[1]));
  for (const k of Object.keys(labels)) {
    const m = /#(\d+)/.exec(k);
    if (m && value.includes(k)) n = Math.max(n, Number(m[1]));
  }
  return `[Image #${n + 1}]`;
}

export function mentionWithLabels(names: string[], value: string, labels: ImageLabels): { text: string; labels: ImageLabels } {
  const out: string[] = [];
  const next = { ...labels };
  let cur = value;
  for (const n of names) {
    if (!isImageName(n)) {
      out.push(`@in/${n}`);
      continue;
    }
    const label = nextLabel(cur, next);
    next[label] = `in/${n}`;
    out.push(label);
    cur += ` ${label}`;
  }
  return { text: out.join(" "), labels: next };
}

export function expandLabels(text: string, labels: ImageLabels): string {
  return text.replace(LABEL, (all) => (labels[all] ? `@${labels[all]}` : all));
}
