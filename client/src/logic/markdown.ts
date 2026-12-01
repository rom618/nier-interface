export type MdBlock =
  | { type: "h"; level: number; text: string }
  | { type: "p"; text: string }
  | { type: "ul"; items: string[] }
  | { type: "code"; text: string };

export function parseMarkdown(src: string): MdBlock[] {
  const out: MdBlock[] = [];
  const lines = src.replace(/\r/g, "").split("\n");
  let para: string[] = [];
  let list: string[] | null = null;
  const flush = () => {
    if (para.length) out.push({ type: "p", text: para.join(" ") });
    para = [];
    if (list) out.push({ type: "ul", items: list });
    list = null;
  };
  for (let i = 0; i < lines.length; i++) {
    const l = lines[i];
    if (l.startsWith("```")) {
      flush();
      const code: string[] = [];
      i++;
      while (i < lines.length && !lines[i].startsWith("```")) code.push(lines[i++]);
      out.push({ type: "code", text: code.join("\n") });
      continue;
    }
    const h = /^(#{1,3})\s+(.*)$/.exec(l);
    if (h) {
      flush();
      out.push({ type: "h", level: h[1].length, text: h[2] });
      continue;
    }
    const li = /^\s*[-*]\s+(.*)$/.exec(l);
    if (li) {
      if (para.length) flush();
      (list ??= []).push(li[1]);
      continue;
    }
    if (!l.trim()) {
      flush();
      continue;
    }
    if (list) flush();
    para.push(l.trim());
  }
  flush();
  return out;
}

export type Inline = { t: "text" | "code" | "b"; s: string };

export function parseInline(text: string): Inline[] {
  const out: Inline[] = [];
  for (const part of text.split(/(`[^`]+`|\*\*[^*]+\*\*)/g)) {
    if (!part) continue;
    if (part.startsWith("`") && part.endsWith("`") && part.length > 2) out.push({ t: "code", s: part.slice(1, -1) });
    else if (part.startsWith("**") && part.endsWith("**") && part.length > 4) out.push({ t: "b", s: part.slice(2, -2) });
    else out.push({ t: "text", s: part });
  }
  return out;
}
