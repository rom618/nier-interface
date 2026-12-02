import { useEffect, useState } from "react";

interface MermaidApi {
  initialize: (c: Record<string, unknown>) => void;
  render: (id: string, src: string) => Promise<{ svg: string }>;
}

interface KatexApi {
  renderToString: (tex: string, o: Record<string, unknown>) => string;
}

export type Loader<T> = () => Promise<T>;

const loadMermaid: Loader<MermaidApi> = () => import("mermaid").then((m) => m.default as unknown as MermaidApi);
const loadKatex: Loader<KatexApi> = async () => {
  const [k] = await Promise.all([import("katex"), import("katex/dist/katex.min.css")]);
  return k.default as unknown as KatexApi;
};

function tokenColor(name: string, fallback: string): string {
  if (typeof document === "undefined") return fallback;
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim() || fallback;
}

export function mermaidConfig(read: (name: string, fallback: string) => string = tokenColor) {
  const text = read("--text", "black");
  const bg = read("--surface", "white");
  return {
    startOnLoad: false,
    securityLevel: "strict",
    theme: "base",
    themeVariables: {
      background: bg,
      primaryColor: read("--surface-2", bg),
      primaryTextColor: text,
      primaryBorderColor: read("--border", text),
      lineColor: read("--text-muted", text),
      secondaryColor: read("--accent-soft", bg),
      tertiaryColor: bg,
      textColor: text,
      fontFamily: read("--font-body", "sans-serif"),
    },
  };
}

export type Drawn = { ok: true; svg: string } | { ok: false; error: string };

let seq = 0;

export async function drawMermaid(src: string, load: Loader<MermaidApi> = loadMermaid): Promise<Drawn> {
  try {
    const m = await load();
    m.initialize(mermaidConfig());
    const r = await m.render(`mmd${seq++}`, src);
    return { ok: true, svg: r.svg };
  } catch (e) {
    return { ok: false, error: e instanceof Error ? e.message : String(e) };
  }
}

export async function drawMath(tex: string, display: boolean, load: Loader<KatexApi> = loadKatex): Promise<Drawn> {
  try {
    const k = await load();
    return { ok: true, svg: k.renderToString(tex, { displayMode: display, throwOnError: true, trust: false, strict: "ignore" }) };
  } catch (e) {
    return { ok: false, error: e instanceof Error ? e.message : String(e) };
  }
}

function useDrawn(key: string, draw: () => Promise<Drawn>): Drawn | null {
  const [res, setRes] = useState<Drawn | null>(null);
  useEffect(() => {
    let live = true;
    setRes(null);
    void draw().then((r) => {
      if (live) setRes(r);
    });
    return () => {
      live = false;
    };
  }, [key]);
  return res;
}

export function Diagram({ source }: { source: string }) {
  const res = useDrawn(source, () => drawMermaid(source));
  if (res && !res.ok) {
    return (
      <div className="code diagram failed" data-state="failed" title={res.error}>
        <pre>{source}</pre>
      </div>
    );
  }
  if (!res) {
    return (
      <div className="diagram pending" data-state="pending">
        <pre>{source}</pre>
      </div>
    );
  }
  return <div className="diagram" data-state="ready" dangerouslySetInnerHTML={{ __html: res.svg }} />;
}

export function Tex({ tex, display }: { tex: string; display: boolean }) {
  const res = useDrawn(`${display}:${tex}`, () => drawMath(tex, display));
  if (res && res.ok) return <span className={display ? "math display" : "math"} data-state="ready" dangerouslySetInnerHTML={{ __html: res.svg }} />;
  return (
    <span className={display ? "math display raw" : "math raw"} data-state={res ? "failed" : "pending"}>
      {tex}
    </span>
  );
}
