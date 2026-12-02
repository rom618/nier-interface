import { type KeyboardEvent, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ApiError, listFiles, uploadFile } from "../api/client";
import { attachmentName, insertAt, mentionText } from "../logic/attach";
import { fitHeight } from "../logic/autosize";
import { drafts } from "../logic/drafts";
import { userMessages } from "../logic/events";
import { cycleMode, openAgents, sendComposer, toast } from "../store/actions";
import { useCurrent, useCurrentAgents } from "../store/selectors";
import { set, useStore } from "../store/store";
import { IconSend } from "./Icon";
import { Outbox } from "./Rail";
import { Prompt, usePrompt } from "./Prompt";

const SLASH: [string, string][] = [
  ["agents", "Browse sub-agents and background tasks"],
  ["permissions", "Set the permission mode: default, accept edits, plan, auto"],
  ["model", "Switch model"],
  ["compact", "Summarize the conversation to free context"],
  ["clear", "Start a fresh conversation"],
  ["rewind", "Go back to an earlier message"],
  ["resume", "Resume an earlier conversation"],
  ["memory", "Edit memory files"],
  ["status", "Show engine, model and usage"],
  ["cost", "Show points spent in this topic"],
  ["help", "Show all shortcuts"],
];

interface Ac {
  type: "slash" | "file";
  items: [string, string][];
  sel: number;
  from: number;
}

export function Composer() {
  const cur = useCurrent();
  const events = useStore((s) => (s.current === null ? undefined : s.events[s.current]));
  const shell = useStore((s) => s.shell);
  const detail = useStore((s) => s.detail);
  const agents = useCurrentAgents();
  const { items: blockers } = usePrompt();
  const [value, setValueRaw] = useState("");
  const [ac, setAc] = useState<Ac | null>(null);
  const hist = useRef<{ idx: number }>({ idx: -1 });
  const ta = useRef<HTMLTextAreaElement>(null);
  const fileSeq = useRef(0);
  const threadId = cur?.thread.id ?? null;
  const mode = cur?.topic.perm_mode ?? "auto";

  const setValue = (v: string) => {
    setValueRaw(v);
    drafts.set(threadId, v);
  };

  useEffect(() => {
    setValueRaw(drafts.get(threadId));
    setAc(null);
    hist.current.idx = -1;
  }, [threadId]);

  useEffect(() => {
    const on = (e: Event) => {
      const text = (e as CustomEvent<string>).detail;
      setValueRaw(text);
      setTimeout(() => ta.current?.focus(), 0);
    };
    window.addEventListener("nier-fill-composer", on);
    return () => window.removeEventListener("nier-fill-composer", on);
  }, []);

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

  const history = userMessages(events ?? []);

  const updateAc = (v: string, caret: number) => {
    if (!shell && /^\/\S*$/.test(v)) {
      const q = v.slice(1).toLowerCase();
      const items = SLASH.filter((s) => s[0].startsWith(q)).map((s) => ["/" + s[0], s[1]] as [string, string]);
      setAc(items.length ? { type: "slash", items, sel: 0, from: 0 } : null);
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
    if (ac.type === "slash") setValue(it[0] + " ");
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
    const saved: string[] = [];
    for (const f of files) {
      const data = await f.arrayBuffer();
      let done = false;
      for (let attempt = 0; attempt < 5 && !done; attempt++) {
        const name = attachmentName(f, new Date(), attempt);
        if (!name) {
          toast(`${f.name}: name not allowed`);
          break;
        }
        try {
          await uploadFile(topic, name, data, false);
          saved.push(name);
          done = true;
        } catch (e) {
          if (!(e instanceof ApiError && e.status === 409)) {
            toast(`${name}: ${e instanceof Error ? e.message : "upload failed"}`);
            break;
          }
        }
      }
    }
    if (!saved.length) return;
    const next = insertAt(box?.value ?? value, Math.min(pos, (box?.value ?? value).length), mentionText(saved));
    setValue(next.value);
    setTimeout(() => {
      ta.current?.focus();
      ta.current?.setSelectionRange(next.caret, next.caret);
    }, 0);
  };

  const submit = async (text: string) => {
    const t = text.trim();
    if (!t) return;
    const isShell = shell;
    setAc(null);
    const ok = await sendComposer(t, isShell);
    if (ok) {
      setValue("");
      hist.current.idx = -1;
      if (t.startsWith("/") && !isShell) return;
    }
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
        if (ac.type === "slash") {
          const it = ac.items[ac.sel];
          setAc(null);
          void submit(it[0]);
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
      void submit(box.value);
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
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      e.stopPropagation();
      setValue(box.value.slice(0, box.selectionStart));
    }
  };

  const running = agents.filter((a) => a.state === "running").length;
  const asking = blockers.length > 0;

  return (
    <div className={`composer${asking ? " asking" : ""}`}>
      <Outbox />
      <Prompt />
      <div className="cmeta">
        <span id="modeBtn" hidden={mode === "auto" || cur?.topic.engine === "pi"} role="button" tabIndex={0} onClick={cycleMode}>
          permissions: {mode}
        </span>
        <span id="shellTag" hidden={!shell}>
          shell mode
        </span>
        <span id="detailTag" hidden={!detail}>
          detailed transcript
        </span>
        <span id="engineNote" hidden={cur?.topic.engine !== "pi"}>
          pi, no permission prompts
        </span>
        <span className="sp" />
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
        <div className={`cbox${shell ? " shell" : ""}`} id="cbox">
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
              setValue(v);
              updateAc(v, e.target.selectionStart);
            }}
            onKeyDown={onKeyDown}
            onPaste={(e) => {
              const files = Array.from(e.clipboardData.files);
              if (!files.length) return;
              e.preventDefault();
              void attach(files);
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
          <button className="send" id="send" aria-label="Send" onClick={() => void submit(value)}>
            <IconSend />
          </button>
        </div>
      </div>
    </div>
  );
}
