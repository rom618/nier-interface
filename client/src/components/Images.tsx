import { useEffect, useRef, useState } from "react";
import { fetchRaw } from "../api/client";
import { imageType } from "../logic/files";
import { type View, fitView, zoomAt } from "../logic/images";
import { set, useStore } from "../store/store";

const cache = new Map<string, Promise<string>>();

function imageUrl(topic: number, path: string): Promise<string> {
  const key = `${topic}:${path}`;
  let p = cache.get(key);
  if (!p) {
    p = fetchRaw(topic, path).then((b) => URL.createObjectURL(new Blob([b], { type: imageType(path) })));
    p.catch(() => cache.delete(key));
    cache.set(key, p);
  }
  return p;
}

function useImage(topic: number, path: string): string | null | "error" {
  const [url, setUrl] = useState<string | null | "error">(null);
  useEffect(() => {
    let live = true;
    imageUrl(topic, path)
      .then((u) => live && setUrl(u))
      .catch(() => live && setUrl("error"));
    return () => {
      live = false;
    };
  }, [topic, path]);
  return url;
}

function Thumb({ topic, path, onOpen }: { topic: number; path: string; onOpen: () => void }) {
  const url = useImage(topic, path);
  const name = path.split("/").pop() ?? path;
  if (url === "error") return <span className="imgmiss">{name} could not be loaded</span>;
  return (
    <button
      className="thumb"
      data-path={path}
      title={`${name}: click to open`}
      onClick={(e) => {
        e.stopPropagation();
        onOpen();
      }}
    >
      {url ? <img src={url} alt={name} loading="lazy" /> : <span className="thumbwait" />}
    </button>
  );
}

export function ImageStrip({ topic, paths }: { topic: number | null; paths: string[] }) {
  if (topic === null || !paths.length) return null;
  return (
    <div className="imgstrip">
      {paths.map((p, i) => (
        <Thumb key={p} topic={topic} path={p} onOpen={() => set({ lightbox: { topic, paths, index: i } })} />
      ))}
    </div>
  );
}

export function Lightbox() {
  const lb = useStore((s) => s.lightbox);
  if (!lb) return null;
  return <LightboxView key={`${lb.topic}:${lb.paths[lb.index]}`} topic={lb.topic} paths={lb.paths} index={lb.index} />;
}

function LightboxView({ topic, paths, index }: { topic: number; paths: string[]; index: number }) {
  const path = paths[index];
  const url = useImage(topic, path);
  const box = useRef<HTMLDivElement>(null);
  const img = useRef<HTMLImageElement>(null);
  const [view, setView] = useState<View | null>(null);
  const fit = useRef<View | null>(null);
  const drag = useRef<{ id: number; x: number; y: number } | null>(null);
  const pts = useRef(new Map<number, { x: number; y: number }>());
  const pinch = useRef<number | null>(null);
  const close = () => set({ lightbox: null });
  const go = (d: number) => {
    const i = index + d;
    if (i >= 0 && i < paths.length) set({ lightbox: { topic, paths, index: i } });
  };
  const center = () => {
    const r = box.current!.getBoundingClientRect();
    return { x: r.width / 2, y: r.height / 2 };
  };
  const zoom = (f: number, px?: number, py?: number) =>
    setView((v) => {
      if (!v) return v;
      const c = center();
      return zoomAt(v, f, px ?? c.x, py ?? c.y);
    });
  const doFit = () => fit.current && setView(fit.current);
  const actual = () => {
    const el = img.current;
    const c = center();
    if (el) setView({ scale: 1, x: c.x - el.naturalWidth / 2, y: c.y - el.naturalHeight / 2 });
  };

  useEffect(() => {
    const on = (e: KeyboardEvent) => {
      const k = e.key;
      if (k === "Escape") close();
      else if (k === "ArrowRight") go(1);
      else if (k === "ArrowLeft") go(-1);
      else if (k === "+" || k === "=") zoom(1.25);
      else if (k === "-") zoom(0.8);
      else if (k === "0") doFit();
      else if (k === "1") actual();
      else return;
      e.preventDefault();
      e.stopPropagation();
    };
    window.addEventListener("keydown", on, true);
    return () => window.removeEventListener("keydown", on, true);
  });

  const onLoad = () => {
    const el = img.current;
    const r = box.current?.getBoundingClientRect();
    if (!el || !r) return;
    fit.current = fitView(el.naturalWidth, el.naturalHeight, r.width - 32, r.height - 32);
    fit.current = { ...fit.current, x: fit.current.x + 16, y: fit.current.y + 16 };
    setView(fit.current);
  };

  const local = (e: { clientX: number; clientY: number }) => {
    const r = box.current!.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  };

  const name = path.split("/").pop() ?? path;
  return (
    <div className="lightbox" id="lightbox" role="dialog" aria-label={name}>
      <div className="lbbar">
        <span className="lbname">
          {name}
          {paths.length > 1 && <small>{` ${index + 1} of ${paths.length}`}</small>}
        </span>
        <span className="lbtools">
          {paths.length > 1 && (
            <>
              <button aria-label="Previous image" disabled={index === 0} onClick={() => go(-1)}>
                {"<"}
              </button>
              <button aria-label="Next image" disabled={index === paths.length - 1} onClick={() => go(1)}>
                {">"}
              </button>
            </>
          )}
          <button aria-label="Zoom out" onClick={() => zoom(0.8)}>
            {"−"}
          </button>
          <span className="lbpct" id="lbPct">
            {view ? `${Math.round(view.scale * 100)}%` : ""}
          </span>
          <button aria-label="Zoom in" onClick={() => zoom(1.25)}>
            +
          </button>
          <button id="lbFit" onClick={doFit}>
            Fit
          </button>
          <button id="lbActual" onClick={actual}>
            1:1
          </button>
          <button className="lbclose" aria-label="Close" onClick={close}>
            {"✕"}
          </button>
        </span>
      </div>
      <div
        className="lbstage"
        ref={box}
        onWheel={(e) => {
          const p = local(e);
          zoom(e.deltaY < 0 ? 1.15 : 1 / 1.15, p.x, p.y);
        }}
        onDoubleClick={(e) => {
          const p = local(e);
          if (view && fit.current && view.scale > fit.current.scale * 1.05) doFit();
          else zoom(2, p.x, p.y);
        }}
        onPointerDown={(e) => {
          (e.target as HTMLElement).setPointerCapture?.(e.pointerId);
          pts.current.set(e.pointerId, local(e));
          if (pts.current.size === 1) drag.current = { id: e.pointerId, ...local(e) };
          else drag.current = null;
        }}
        onPointerMove={(e) => {
          if (!pts.current.has(e.pointerId)) return;
          const p = local(e);
          pts.current.set(e.pointerId, p);
          if (pts.current.size === 2) {
            const [a, b] = [...pts.current.values()];
            const d = Math.hypot(a.x - b.x, a.y - b.y);
            if (pinch.current) zoom(d / pinch.current, (a.x + b.x) / 2, (a.y + b.y) / 2);
            pinch.current = d;
            return;
          }
          const g = drag.current;
          if (!g || g.id !== e.pointerId) return;
          setView((v) => (v ? { ...v, x: v.x + p.x - g.x, y: v.y + p.y - g.y } : v));
          drag.current = { id: e.pointerId, ...p };
        }}
        onPointerUp={(e) => {
          pts.current.delete(e.pointerId);
          pinch.current = null;
          drag.current = null;
        }}
        onPointerCancel={(e) => {
          pts.current.delete(e.pointerId);
          pinch.current = null;
          drag.current = null;
        }}
        onClick={(e) => {
          if (e.target === e.currentTarget && view && fit.current && view.scale <= fit.current.scale * 1.05) close();
        }}
      >
        {url === "error" && <p className="note">This image could not be loaded.</p>}
        {url && url !== "error" && (
          <img
            ref={img}
            src={url}
            alt={name}
            draggable={false}
            onLoad={onLoad}
            style={view ? { transform: `translate(${view.x}px, ${view.y}px) scale(${view.scale})` } : { visibility: "hidden" }}
          />
        )}
      </div>
    </div>
  );
}
