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
