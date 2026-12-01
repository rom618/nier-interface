import { useEffect, useRef } from "react";
import type { Item } from "../api/types";
import { ageStr, minutesSince } from "../logic/format";
import {
  type FormState,
  answerText,
  choicesOf,
  cursorOf,
  initialForm,
  isAnswered,
  readyAnswers,
} from "../logic/promptForm";
import {
  promptClamp,
  promptFree,
  promptGo,
  promptSelect,
  promptTab,
  dismissItem,
  runScript,
  sendAnswers,
} from "../store/actions";
import { blockersOf, currentTopicId } from "../store/selectors";
import { getState, set, useStore } from "../store/store";
import { Btn, LinkBtn, useNow } from "./Primitives";
import { ScriptText } from "./ScriptText";

const TABN: Record<string, string> = {
  question: "Question",
  permission: "Permission",
  script: "Script",
  check: "Check",
  decision: "Decision",
  later: "Check",
  proposal: "Proposal",
};

export function usePrompt(): { items: Item[]; form: FormState; topic: number | null } {
  const topic = useStore(currentTopicId);
  const all = useStore((s) => s.items);
  const forms = useStore((s) => s.forms);
  const items = all
    .filter((t) => !t.closed && t.blocking && t.topic_id === topic)
    .sort((a, b) => a.created - b.created);
  const form = (topic !== null && forms[topic]) || initialForm();
  return { items, form, topic };
}

export function Prompt() {
  const { items, form } = usePrompt();
  const now = useNow(30000);
  const viewScript = useStore((s) => s.viewScriptId);
  const itemNote = useStore((s) => s.itemNote);
  const inputRef = useRef<HTMLInputElement>(null);
  const n = items.length;
  const idx = Math.min(form.idx, n);

  useEffect(() => {
    promptClamp();
  }, [n]);

  const sel = idx < n ? form.answers[items[idx].id]?.sel : undefined;
  const wantsInput = idx < n && sel !== undefined && !!choicesOf(items[idx])[sel]?.free;
  useEffect(() => {
    if (wantsInput) inputRef.current?.focus();
  }, [wantsInput, idx]);

  if (!n) return null;
  const ready = readyAnswers(items, form);
  const cnt = ready.length;
  const item = idx < n ? items[idx] : null;

  return (
    <div className="prompt" id="prompt">
      <div className="prh">
        <div className="ptabs" role="tablist">
          {items.map((t, i) => (
            <button key={t.id} className={`ptab${i === idx ? " on" : ""}`} role="tab" aria-selected={i === idx} onClick={() => promptTab(i)}>
              {TABN[t.kind]}
              {isAnswered(t, form) && (
                <>
                  {" "}
                  <span className="okc">{"\u2713"}</span>
                </>
              )}
            </button>
          ))}
          <button className={`ptab${idx === n ? " on" : ""}`} role="tab" aria-selected={idx === n} onClick={() => promptTab(n)}>
            Review
          </button>
        </div>
        <div className="prnav2">
          <Btn small variant="ghost" disabled={idx === 0} onClick={() => promptGo(-1)}>
            Previous
          </Btn>
          {idx < n ? (
            <Btn small onClick={() => promptGo(1)}>
              {idx === n - 1 ? "Review" : "Next"}
            </Btn>
          ) : (
            <Btn small variant="primary" disabled={!cnt} data-pr="send" onClick={() => void sendAnswers()}>
              Send answers{cnt ? ` (${cnt})` : ""}
            </Btn>
          )}
        </div>
      </div>
      {item ? (
        <>
          <p className="prq">
            {item.kind === "script" ? (
              <>
                <b>{item.name}</b> {item.what}
              </>
            ) : (
              item.text
            )}{" "}
            <span className="prw">waiting {ageStr(minutesSince(item.created, now))}</span>
          </p>
          {item.kind === "permission" && item.cmd?.trim() && <pre className="cmd">{item.cmd}</pre>}
          {item.kind === "script" ? (
            item.run ? (
              <pre className="out">{item.run.lines.slice(-4).join("\n") || "starting..."}</pre>
            ) : (
              <>
                <div className="actions">
                  <Btn small variant="primary" onClick={() => void runScript(item)}>
                    {item.sudo ? "Run, asks your password" : "Run"}
                  </Btn>
                  <LinkBtn onClick={() => set({ viewScriptId: viewScript === item.id ? null : item.id })}>view script</LinkBtn>
                  <LinkBtn data-act="dismiss" onClick={() => dismissItem(item.id)}>Not now</LinkBtn>
                </div>
                {itemNote[item.id] && <div className="fst">{itemNote[item.id]}</div>}
                {viewScript === item.id && <ScriptText item={item} />}
              </>
            )
          ) : (
            <>
              <div className="opts" role="radiogroup">
                {choicesOf(item).map((c, i) => {
                  const on = sel === i;
                  const kb = form.answers[item.id]?.kb && cursorOf(form, item) === i;
                  return (
                    <button key={c.label} className={`opt${on ? " on" : ""}${kb ? " cur" : ""}`} role="radio" aria-checked={on} onClick={() => promptSelect(i)}>
                      <i className="rd" />
                      {c.label}
                    </button>
                  );
                })}
              </div>
              {wantsInput && (
                <input
                  ref={inputRef}
                  className="pfin"
                  placeholder="Your answer"
                  aria-label="Your answer"
                  value={form.answers[item.id]?.free ?? ""}
                  onChange={(e) => promptFree(item.id, e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !e.ctrlKey && !e.metaKey) {
                      e.preventDefault();
                      promptGo(1);
                    }
                  }}
                />
              )}
            </>
          )}
        </>
      ) : (
        <div className="rvl">
          {items.map((t, i) => {
            const a = t.kind === "script" ? (t.run ? "running" : "not run yet") : isAnswered(t, form) ? answerText(t, form) : "not answered";
            return (
              <button key={t.id} className="rvr" onClick={() => promptTab(i)}>
                <span>{t.kind === "script" ? t.name : t.text}</span>
                <span className="rva">{a}</span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}

export function promptOpen(): boolean {
  const s = getState();
  return blockersOf(s, currentTopicId(s)).length > 0;
}
