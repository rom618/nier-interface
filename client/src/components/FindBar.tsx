import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { setFind } from "../store/actions";
import { useStore } from "../store/store";

interface HighlightApi {
  highlights?: Map<string, unknown>;
}

function highlightRegistry(): Map<string, unknown> | null {
  const css = (globalThis as { CSS?: HighlightApi }).CSS;
  return css?.highlights ?? null;
}

export function findRanges(root: Element, query: string): Range[] {
  const q = query.toLowerCase();
  if (!q) return [];
  const out: Range[] = [];
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    const text = (n.textContent ?? "").toLowerCase();
    for (let i = text.indexOf(q); i >= 0; i = text.indexOf(q, i + q.length)) {
      const r = document.createRange();
      r.setStart(n, i);
      r.setEnd(n, i + q.length);
      out.push(r);
    }
  }
  return out;
}

function paint(ranges: Range[], cur: number) {
  const reg = highlightRegistry();
  document.querySelectorAll(".find-cur").forEach((el) => el.classList.remove("find-cur"));
  if (reg && typeof Highlight !== "undefined") {
    reg.set("find", new Highlight(...ranges.filter((_, i) => i !== cur)));
    reg.set("find-cur", new Highlight(...(ranges[cur] ? [ranges[cur]] : [])));
  } else ranges[cur]?.startContainer.parentElement?.closest(".msg")?.classList.add("find-cur");
}

function unpaint() {
  const reg = highlightRegistry();
  reg?.delete("find");
  reg?.delete("find-cur");
  document.querySelectorAll(".find-cur").forEach((el) => el.classList.remove("find-cur"));
}

export function FindBar() {
  const open = useStore((s) => s.find);
  return open ? <FindBarOpen /> : null;
}

function FindBarOpen() {
  const [query, setQuery] = useState("");
  const [cur, setCur] = useState(0);
  const [count, setCount] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const size = useStore((s) => (s.current === null ? 0 : (s.events[s.current]?.length ?? 0)));
  const current = useStore((s) => s.current);

  useEffect(() => {
    input.current?.focus();
    input.current?.select();
    return unpaint;
  }, []);

  useEffect(() => {
    const root = document.getElementById("inner");
    const ranges = root ? findRanges(root, query) : [];
    setCount(ranges.length);
    const at = ranges.length ? Math.min(cur, ranges.length - 1) : 0;
    const fold = ranges[at]?.startContainer.parentElement?.closest("details.sent");
    if (fold instanceof HTMLDetailsElement) fold.open = true;
    paint(ranges, at);
    ranges[at]?.startContainer.parentElement?.scrollIntoView({ block: "center" });
  }, [query, cur, size, current]);

  const step = (d: 1 | -1) => {
    if (!count) return;
    setCur((c) => (c + d + count) % count);
  };

  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter") {
      e.preventDefault();
      step(e.shiftKey ? -1 : 1);
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      setFind(false);
      document.getElementById("msgbox")?.focus();
    }
  };

  return (
    <div className="findbar" id="findbar" role="search">
      <input
        ref={input}
        id="findInput"
        value={query}
        placeholder="Find in this conversation"
        aria-label="Find in this conversation"
        onChange={(e) => {
          setQuery(e.target.value);
          setCur(0);
        }}
        onKeyDown={onKey}
      />
      <span className="fcount" id="findCount">
        {query ? (count ? `${Math.min(cur, count - 1) + 1} of ${count}` : "no matches") : ""}
      </span>
      <button type="button" aria-label="Previous match" onClick={() => step(-1)}>
        &uarr;
      </button>
      <button type="button" aria-label="Next match" onClick={() => step(1)}>
        &darr;
      </button>
      <button type="button" aria-label="Close find" onClick={() => setFind(false)}>
        &times;
      </button>
    </div>
  );
}
