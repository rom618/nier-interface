import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { type ImageLabels } from "../../logic/attach";
import { fitHeight } from "../../logic/autosize";
import { drafts } from "../../logic/drafts";
import { type Pastes } from "../../logic/paste";
import { noteTyping } from "../../store/actions";
import { type UndoStack, newStack, record, redo, undo } from "../../logic/undo";

const LABELS_KEY = "nier-image-labels";
const PASTES_KEY = "nier-pasted-texts";

export function loadPastes(id: number | null): Pastes {
  try {
    return (JSON.parse(localStorage.getItem(PASTES_KEY) ?? "{}") as Record<string, Pastes>)[String(id)] ?? {};
  } catch {
    return {};
  }
}
export function savePastes(id: number | null, pastes: Pastes) {
  try {
    const all = JSON.parse(localStorage.getItem(PASTES_KEY) ?? "{}") as Record<string, Pastes>;
    all[String(id)] = pastes;
    localStorage.setItem(PASTES_KEY, JSON.stringify(all));
  } catch {
    return;
  }
}
export function loadLabels(id: number | null): ImageLabels {
  try {
    return (JSON.parse(localStorage.getItem(LABELS_KEY) ?? "{}") as Record<string, ImageLabels>)[String(id)] ?? {};
  } catch {
    return {};
  }
}
export function saveLabels(id: number | null, labels: ImageLabels) {
  try {
    const all = JSON.parse(localStorage.getItem(LABELS_KEY) ?? "{}") as Record<string, ImageLabels>;
    all[String(id)] = labels;
    localStorage.setItem(LABELS_KEY, JSON.stringify(all));
  } catch {
    return;
  }
}

const undoStacks = new Map<number | null, UndoStack>();
const stackOf = (id: number | null) => {
  let s = undoStacks.get(id);
  if (!s) undoStacks.set(id, (s = newStack()));
  return s;
};

type Ta = RefObject<HTMLTextAreaElement | null>;

function useFill(threadId: number | null, ta: Ta, valueRef: RefObject<string>, setValue: (v: string) => void) {
  useEffect(() => {
    const on = (e: Event) => {
      const text = (e as CustomEvent<string>).detail;
      if (!text) drafts.pushCleared(threadId, valueRef.current);
      setValue(text);
      if (text) setTimeout(() => ta.current?.focus(), 0);
    };
    const onQuote = (e: Event) => {
      const q = (e as CustomEvent<string>).detail;
      const cur = valueRef.current;
      setValue(cur.trim() ? `${cur.replace(/\s+$/, "")}\n\n${q}` : q);
      setTimeout(() => {
        const el = ta.current;
        if (!el) return;
        el.focus();
        el.setSelectionRange(el.value.length, el.value.length);
      }, 0);
    };
    window.addEventListener("nier-fill-composer", on);
    window.addEventListener("nier-quote-composer", onQuote);
    return () => {
      window.removeEventListener("nier-fill-composer", on);
      window.removeEventListener("nier-quote-composer", onQuote);
    };
  }, [threadId]);
}

function useFit(ta: Ta, value: string, valueRef: RefObject<string>) {
  useLayoutEffect(() => {
    const el = ta.current;
    if (el) fitHeight(el, value, 168);
  }, [value]);

  useEffect(() => {
    const el = ta.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    let width = el.getBoundingClientRect().width;
    const ro = new ResizeObserver(() => {
      const w = el.getBoundingClientRect().width;
      if (w === width) return;
      width = w;
      fitHeight(el, valueRef.current, 168);
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
}

export function useDraft(threadId: number | null, ta: RefObject<HTMLTextAreaElement | null>) {
  const [value, setValueRaw] = useState("");
  const [stashed, setStashed] = useState(false);
  const hist = useRef<{ idx: number }>({ idx: -1 });
  const caretNext = useRef<number | null>(null);
  const valueRef = useRef(value);
  valueRef.current = value;

  useLayoutEffect(() => {
    if (caretNext.current === null || !ta.current) return;
    ta.current.setSelectionRange(caretNext.current, caretNext.current);
    caretNext.current = null;
  });

  const setValue = (v: string, typed = false) => {
    record(stackOf(threadId), drafts.get(threadId), v, Date.now(), typed);
    if (typed) noteTyping(threadId, v);
    setValueRaw(v);
    drafts.set(threadId, v);
  };
  const applyUndo = (redoing: boolean) => {
    const cur = drafts.get(threadId);
    const v = redoing ? redo(stackOf(threadId), cur) : undo(stackOf(threadId), cur);
    if (v === null) return false;
    setValueRaw(v);
    drafts.set(threadId, v);
    setTimeout(() => ta.current?.setSelectionRange(v.length, v.length), 0);
    return true;
  };

  useEffect(() => {
    setValueRaw(drafts.get(threadId));
    setStashed(drafts.stashed(threadId) !== "");
    hist.current.idx = -1;
  }, [threadId]);

  useFill(threadId, ta, valueRef, setValue);
  useFit(ta, value, valueRef);

  return { value, setValue, valueRef, stashed, setStashed, hist, caretNext, applyUndo };
}

export type Draft = ReturnType<typeof useDraft>;
