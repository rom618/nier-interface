import { type KeyboardEvent, useEffect, useLayoutEffect, useRef, useState } from "react";
import { listFiles } from "../../api/client";
import type { Held } from "../../api/types";
import { type ImageLabels, clipboardImages, expandLabels, insertAt, mentionWithLabels } from "../../logic/attach";
import { fitHeight } from "../../logic/autosize";
import { type Pastes, addPaste, collapses, expandPastes, hidePaste, labelAt, pasteLabel, pasteStates, showPaste } from "../../logic/paste";
import { drafts, recallList } from "../../logic/drafts";
import { replaceEmoji } from "../../logic/emoji";
import { ctrlCAction, isUltrathink, nextOccurrence, slashToken } from "../../logic/keys";
import { menuFor } from "../../logic/commands";
import { takeBackTarget } from "../../logic/queue";
import { userMessages } from "../../logic/events";
import { cycleMode, interrupt, openAgents, reopenClosedSlot, sendComposer, sendHeldNow, setModal, takeBackHeld, toast, uploadAttachments } from "../../store/actions";
import { useCaps, useCurrent, useCurrentAgents } from "../../store/selectors";
import { allowedCommands, autoNotice, engineLabel } from "../../logic/engines";
import { getState, set, useStore } from "../../store/store";
import { IconAttach, IconSend } from "../Icon";
import { MetaChip } from "../MetaMenu";
import { Outbox } from "../Rail";
import { Prompt, usePrompt } from "../Prompt";
import { type UndoStack, newStack, record, redo, undo } from "../../logic/undo";

const LABELS_KEY = "nier-image-labels";
const PASTES_KEY = "nier-pasted-texts";
function loadPastes(id: number | null): Pastes {
  try {
    return (JSON.parse(localStorage.getItem(PASTES_KEY) ?? "{}") as Record<string, Pastes>)[String(id)] ?? {};
  } catch {
    return {};
  }
}
function savePastes(id: number | null, pastes: Pastes) {
  try {
    const all = JSON.parse(localStorage.getItem(PASTES_KEY) ?? "{}") as Record<string, Pastes>;
    all[String(id)] = pastes;
    localStorage.setItem(PASTES_KEY, JSON.stringify(all));
  } catch {
    return;
  }
}
function loadLabels(id: number | null): ImageLabels {
  try {
    return (JSON.parse(localStorage.getItem(LABELS_KEY) ?? "{}") as Record<string, ImageLabels>)[String(id)] ?? {};
  } catch {
    return {};
  }
}
function saveLabels(id: number | null, labels: ImageLabels) {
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

const NO_HELD: Held[] = [];

interface Ac {
  type: "slash" | "file";
  items: [string, string][];
  sel: number;
  from: number;
  mid?: boolean;
}

export function Composer() {
  const cur = useCurrent();
  const events = useStore((s) => (s.current === null ? undefined : s.events[s.current]));
  const shell = useStore((s) => s.shell);
  const commands = useStore((s) => (s.current === null ? undefined : s.commands[s.current]));
  const detail = useStore((s) => s.detail);
  const agents = useCurrentAgents();
  const caps = useCaps();
  const engines = useStore((s) => s.engines);
  const heldList = useStore((s) => (s.current === null ? NO_HELD : s.held[s.current] ?? NO_HELD));
  const heldCount = heldList.length;
  const readOnly = useStore((s) => s.readOnly);
  const { items: blockers } = usePrompt();
  const [value, setValueRaw] = useState("");
  const [ac, setAc] = useState<Ac | null>(null);
  const [stashed, setStashed] = useState(false);
  const [jumpArmed, setJumpArmed] = useState(false);
  const jumpRef = useRef(false);
  const hist = useRef<{ idx: number }>({ idx: -1 });
  const ta = useRef<HTMLTextAreaElement>(null);
  const caretNext = useRef<number | null>(null);
  useLayoutEffect(() => {
    if (caretNext.current === null || !ta.current) return;
    ta.current.setSelectionRange(caretNext.current, caretNext.current);
    caretNext.current = null;
  });
  const fileIn = useRef<HTMLInputElement>(null);
  const fileSeq = useRef(0);
  const threadId = cur?.thread.id ?? null;
  const mode = cur?.topic.perm_mode ?? "auto";

  const setValue = (v: string, typed = false) => {
    record(stackOf(threadId), drafts.get(threadId), v, Date.now(), typed);
    setValueRaw(v);
    drafts.set(threadId, v);
  };
  const applyUndo = (redoing: boolean) => {
    const cur = drafts.get(threadId);
    const v = redoing ? redo(stackOf(threadId), cur) : undo(stackOf(threadId), cur);
    if (v === null) return false;
    setValueRaw(v);
    drafts.set(threadId, v);
    setAc(null);
    setTimeout(() => ta.current?.setSelectionRange(v.length, v.length), 0);
    return true;
  };

  useEffect(() => {
    setValueRaw(drafts.get(threadId));
    setStashed(drafts.stashed(threadId) !== "");
    jumpRef.current = false;
    setJumpArmed(false);
    setAc(null);
    hist.current.idx = -1;
  }, [threadId]);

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

  useLayoutEffect(() => {
    const el = ta.current;
    if (el) fitHeight(el, value, 168);
  }, [value]);

  const valueRef = useRef(value);
  valueRef.current = value;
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

  const history = recallList(userMessages(events ?? []), drafts.cleared(threadId));

  const updateAc = (v: string, caret: number) => {
    const tok = shell ? null : slashToken(v, caret);
    if (tok && (!tok.atStart || /^\/\S*$/.test(v))) {
      const items = menuFor(tok.query, allowedCommands(commands ?? [], caps)).map((c) => ["/" + c.name, c.desc] as [string, string]);
      setAc(items.length ? { type: "slash", items, sel: 0, from: tok.from, mid: !tok.atStart } : null);
      return;
    }
    const before = v.slice(0, caret);
    const m = /(^|\s)@(\S*)$/.exec(before);
    if (m && cur) {
      const from = before.length - m[2].length - 1;
      const seq = ++fileSeq.current;
      listFiles(cur.topic.id, m[2])
        .then((files) => {
          if (seq !== fileSeq.current) return;
          setAc(files.length ? { type: "file", items: files.map((f) => ["@" + f, ""] as [string, string]), sel: 0, from } : null);
        })
        .catch(() => setAc(null));
      return;
    }
    setAc(null);
  };

  const pick = (i: number) => {
    if (!ac) return;
    const it = ac.items[i];
    if (!it) return;
    if (ac.type === "slash" && ac.mid) {
      const pos = ta.current?.selectionStart ?? value.length;
      const head = value.slice(0, ac.from) + it[0] + " ";
      setValue(head + value.slice(pos));
      setTimeout(() => ta.current?.setSelectionRange(head.length, head.length), 0);
    } else if (ac.type === "slash") setValue(it[0] + " ");
    else {
      const pos = ta.current?.selectionStart ?? value.length;
      setValue(value.slice(0, ac.from) + it[0] + " " + value.slice(pos));
    }
    setAc(null);
    ta.current?.focus();
  };

  const attach = async (files: File[]) => {
    const topic = cur?.topic.id;
    if (topic === undefined || !files.length) return;
    const box = ta.current;
    const pos = box?.selectionStart ?? value.length;
    const saved = await uploadAttachments(topic, files);
    if (!saved.length) return;
    if (getState().shell) set({ shell: false });
    const cur0 = box?.value ?? value;
    const m = mentionWithLabels(saved, cur0, loadLabels(threadId));
    saveLabels(threadId, m.labels);
    const next = insertAt(cur0, Math.min(pos, cur0.length), m.text);
    setValue(next.value);
    setTimeout(() => {
      ta.current?.focus();
      ta.current?.setSelectionRange(next.caret, next.caret);
    }, 0);
  };

  const submit = (text: string, now = false) => {
    const t = expandPastes(expandLabels(text.trim(), loadLabels(threadId)), loadPastes(threadId));
    if (!t) return;
    setAc(null);
    if (!sendComposer(t, shell, now)) return;
    if (shell) set({ shell: false });
    drafts.pushCleared(threadId, t);
    const back = drafts.takeStash(threadId);
    setStashed(false);
    setValue(back);
    hist.current.idx = -1;
  };

  const recall = (idx: number) => {
    const v = history[idx] ?? "";
    if (v.startsWith("!")) {
      set({ shell: true });
      setValue(v.slice(1));
    } else setValue(v);
    setTimeout(() => ta.current?.setSelectionRange(0, 0), 0);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    const box = e.currentTarget;
    if (jumpRef.current) {
      jumpRef.current = false;
      setJumpArmed(false);
      if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        const at = nextOccurrence(box.value, box.selectionStart, e.key);
        if (at !== null) box.setSelectionRange(at, at);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        return;
      }
    }
    if ((e.ctrlKey || e.metaKey) && !e.altKey) {
      const k = e.key.toLowerCase();
      if (e.key === "Enter" && !asking) {
        e.preventDefault();
        e.stopPropagation();
        if (box.value.trim()) submit(box.value, true);
        else if (threadId !== null && heldCount > 0) sendHeldNow(threadId);
        return;
      }
      if (k === "c") {
        const act = ctrlCAction({
          hasSelection: box.selectionStart !== box.selectionEnd,
          boxEmpty: !box.value,
          working: !!agentsWorking(),
        });
        if (act === "clear") {
          e.preventDefault();
          drafts.pushCleared(threadId, box.value);
          setValue("");
          setAc(null);
        } else if (act === "interrupt") {
          e.preventDefault();
          interrupt();
        }
        return;
      }
      if (k === "s") {
        e.preventDefault();
        e.stopPropagation();
        if (box.value) {
          drafts.stash(threadId, box.value);
          setStashed(true);
          setValue("");
          setAc(null);
        } else {
          const back = drafts.takeStash(threadId);
          if (back) {
            setStashed(false);
            setValue(back);
          }
        }
        return;
      }
      if (e.key === "]" && caps.has("jump")) {
        e.preventDefault();
        jumpRef.current = true;
        setJumpArmed(true);
        return;
      }
    }
    if (e.key === "?" && !box.value && !shell && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault();
      setModal("help");
      return;
    }
    if (ac) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const n = ac.items.length;
        setAc({ ...ac, sel: (ac.sel + (e.key === "ArrowDown" ? 1 : n - 1)) % n });
        return;
      }
      if (e.key === "Tab" && !e.shiftKey) {
        e.preventDefault();
        pick(ac.sel);
        return;
      }
      if (e.key === "Enter" && !e.shiftKey) {
        e.preventDefault();
        if (ac.type === "slash" && !ac.mid) {
          const it = ac.items[ac.sel];
          setAc(null);
          submit(it[0]);
          return;
        }
        pick(ac.sel);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setAc(null);
        return;
      }
    }
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      const at = box.selectionStart;
      if (at === box.selectionEnd && at > 0 && box.value[at - 1] === "\\") {
        const v = box.value.slice(0, at - 1) + "\n" + box.value.slice(at);
        caretNext.current = at;
        setValue(v);
        return;
      }
      submit(box.value);
      return;
    }
    if (e.key === "Tab" && e.shiftKey) {
      e.preventDefault();
      cycleMode();
      return;
    }
    if (e.key === "Backspace" && shell && !box.value) {
      set({ shell: false });
      return;
    }
    if (e.key === "ArrowLeft" && !box.value && agents.length) {
      e.preventDefault();
      openAgents();
      return;
    }
    if (e.key === "ArrowUp" && threadId !== null && takeBackTarget(heldList, box.value, box.selectionStart)) {
      e.preventDefault();
      const text = takeBackHeld(threadId);
      if (text !== null) {
        setValue(text);
        setTimeout(() => ta.current?.setSelectionRange(text.length, text.length), 0);
      }
      return;
    }
    if (e.key === "ArrowUp" && box.selectionStart === 0 && history.length) {
      e.preventDefault();
      const i = hist.current.idx < 0 ? history.length - 1 : Math.max(0, hist.current.idx - 1);
      hist.current.idx = i;
      recall(i);
      return;
    }
    if (e.key === "ArrowDown" && hist.current.idx >= 0 && box.selectionStart === box.value.length) {
      e.preventDefault();
      hist.current.idx++;
      if (hist.current.idx >= history.length) {
        hist.current.idx = -1;
        setValue("");
      } else recall(hist.current.idx);
      return;
    }
    if ((e.ctrlKey || e.metaKey) && !e.altKey && (e.key.toLowerCase() === "z" || e.key.toLowerCase() === "y")) {
      e.preventDefault();
      e.stopPropagation();
      const redoing = e.key.toLowerCase() === "y" || e.shiftKey;
      if (!applyUndo(redoing) && !redoing) reopenClosedSlot();
      return;
    }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      e.stopPropagation();
      setValue(box.value.slice(0, box.selectionStart));
    }
  };

  const agentsWorking = () => {
    const s = getState();
    return threadId !== null && (!!s.activity[threadId]?.running || s.workers[threadId] === "working");
  };

  const running = agents.filter((a) => a.state === "running").length;
  const asking = blockers.length > 0;
  useEffect(() => {
    // WebKitGTK keeps the focus in the hidden box, where the form's keys would type into or send the draft
    if (asking && document.activeElement === ta.current) ta.current?.blur();
  }, [asking]);

  if (readOnly) {
    return (
      <div className="composer ro">
        <Prompt />
        <div className="sysline" id="roNote">
          Read-only on this device
        </div>
      </div>
    );
  }

  return (
    <div className={`composer${asking ? " asking" : ""}`}>
      <Outbox />
      <Prompt />
      <div className="cmeta">
        <span id="modeBtn" hidden={mode === "auto" || !caps.has("permission_modes")} role="button" tabIndex={0} onClick={cycleMode}>
          permissions: {mode}
        </span>
        <span id="shellTag" hidden={!shell}>
          shell mode
        </span>
        <span id="detailTag" hidden={!detail}>
          detailed transcript
        </span>
        <span id="engineNote" title={cur ? autoNotice(engineLabel(engines, cur.thread.engine)) : undefined} hidden={!cur || !engines[cur.thread.engine] || caps.has("permission_hold")}>
          {cur && engineLabel(engines, cur.thread.engine)} · Auto, no permission check
        </span>
        <span id="stashTag" hidden={!stashed}>
          stashed
        </span>
        <span id="ultraTag" hidden={!isUltrathink(value)}>
          ultrathink
        </span>
        <span id="jumpTag" hidden={!jumpArmed}>
          jump to: type a character
        </span>
        <span className="sp" />
        <MetaChip />
        <button id="agBtn" hidden={!agents.length} onClick={() => openAgents()}>
          &larr; {running ? `${running} agent${running > 1 ? "s" : ""} running` : "agents"}
        </button>
      </div>
      <div className="cbw">
        {ac && (
          <div className="ac" id="ac">
            {ac.items.map((it, i) => (
              <button
                key={it[0]}
                className={`aci${i === ac.sel ? " sel" : ""}`}
                tabIndex={-1}
                onMouseDown={(e) => {
                  e.preventDefault();
                  pick(i);
                }}
              >
                <b>{it[0]}</b>
                <span>{it[1]}</span>
              </button>
            ))}
          </div>
        )}
        {!shell && <PastedChips value={value} pastes={loadPastes(threadId)} onChange={(v) => setValue(v, true)} />}
        <div className={`cbox${shell ? " shell" : ""}`} id="cbox">
          {shell && (
            <span className="shmark" aria-hidden="true">
              !
            </span>
          )}
          {!shell && (
            <>
              <button type="button" className="attachb" id="attachBtn" aria-label="Add files" title="Add files (or paste, or drop them on the box)" onClick={() => fileIn.current?.click()}>
                <IconAttach />
              </button>
              <input
                ref={fileIn}
                id="attachIn"
                type="file"
                multiple
                hidden
                onChange={(e) => {
                  const files = Array.from(e.target.files ?? []);
                  e.target.value = "";
                  void attach(files);
                }}
              />
            </>
          )}
          <textarea
            ref={ta}
            id="msgbox"
            rows={1}
            value={value}
            placeholder={shell ? "Shell command" : "Write to this thread"}
            aria-label="Message"
            onChange={(e) => {
              let v = e.target.value;
              if (!shell && v.startsWith("!")) {
                set({ shell: true });
                v = v.slice(1);
              }
              if (e.target.selectionStart === e.target.value.length) v = replaceEmoji(v);
              setValue(v, true);
              updateAc(v, e.target.selectionStart);
            }}
            onKeyDown={onKeyDown}
            onClick={(e) => {
              const box = e.currentTarget;
              if (box.selectionStart !== box.selectionEnd) return;
              const pastes = loadPastes(threadId);
              const label = labelAt(box.value, box.selectionStart, pastes);
              if (label) setValue(showPaste(box.value, label, pastes), true);
            }}
            onPaste={(e) => {
              const files = Array.from(e.clipboardData.files);
              if (files.length) {
                e.preventDefault();
                void attach(files);
                return;
              }
              if (e.clipboardData.types.includes("text/plain")) {
                const text = e.clipboardData.getData("text/plain");
                if (shell || !collapses(text)) return;
                e.preventDefault();
                const box = e.currentTarget;
                const pastes = loadPastes(threadId);
                const label = pasteLabel(text, box.value, pastes);
                savePastes(threadId, addPaste(pastes, label, text));
                const start = box.selectionStart;
                const rest = box.value.slice(0, start) + box.value.slice(box.selectionEnd);
                const next = insertAt(rest, start, label);
                setValue(next.value, true);
                setTimeout(() => ta.current?.setSelectionRange(next.caret, next.caret), 0);
                return;
              }
              e.preventDefault();
              navigator.clipboard
                .read()
                .then(clipboardImages)
                .then(attach, (err: unknown) => toast(`Paste: ${err instanceof Error ? err.message : "clipboard not readable"}`));
            }}
            onDragOver={(e) => {
              if (e.dataTransfer.types.includes("Files")) e.preventDefault();
            }}
            onDrop={(e) => {
              const files = Array.from(e.dataTransfer.files);
              if (!files.length) return;
              e.preventDefault();
              void attach(files);
            }}
          />
          <button className="send" id="send" aria-label="Send" onClick={() => submit(value)}>
            <IconSend />
          </button>
        </div>
      </div>
    </div>
  );
}

function PastedChips({ value, pastes, onChange }: { value: string; pastes: Pastes; onChange: (v: string) => void }) {
  const list = pasteStates(value, pastes);
  if (!list.length) return null;
  return (
    <div className="pastes" id="pastes">
      {list.map((p) => (
        <button
          key={p.label}
          type="button"
          className={`pastec${p.shown ? " on" : ""}`}
          title={p.shown ? "Fold it back into its label" : "Show the text in the box"}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => onChange(p.shown ? hidePaste(value, p.label, pastes) : showPaste(value, p.label, pastes))}
        >
          {p.label.replace(/^\[|\]$/g, "")} {"\u00b7"} {p.shown ? "Hide" : "Show"}
        </button>
      ))}
    </div>
  );
}
