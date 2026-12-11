import { type RefObject, useEffect, useLayoutEffect, useRef } from "react";
import type { Item } from "../api/types";
import { diffOf } from "../logic/diff";
import { ageStr, minutesSince } from "../logic/format";
import {
  type FormState,
  answerText,
  choicesOf,
  chatOffered,
  cursorOf,
  formSends,
  initialForm,
  isAnswered,
  loneFree,
  isPicked,
  readyAnswers,
  takesComment,
  showsFree,
} from "../logic/promptForm";
import {
  promptChat,
  promptClamp,
  promptFree,
  promptGo,
  promptSelect,
  promptTab,
  dismissItem,
  runScript,
  sendAnswers,
  toast,
  uploadAttachments,
} from "../store/actions";
import { promptKey } from "../keyboard";
import { scriptLabel } from "../logic/topics";
import { blockerList, blockersOf, currentTopicId } from "../store/selectors";
import { getState, set, useStore } from "../store/store";
import { Btn, useNow } from "./Primitives";
import { DiffView } from "./DiffView";
import { IconAttach } from "./Icon";
import { fitHeight } from "../logic/autosize";
import { clipboardImages, insertAt, mentionText } from "../logic/attach";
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

const DROP_AT = 6;
const WORDS = 4;

function tabLabelsOf(items: Item[]): string[] {
  const names = items.map((t) => (t.form ? t.form.header : TABN[t.kind]));
  return items.map((t, i) => {
    if (!t.form || new Set(names).size === names.length) return names[i];
    const w = t.form.question.trim().split(/\s+/);
    return `${w.slice(0, WORDS).join(" ")}${w.length > WORDS ? "\u2026" : ""}`;
  });
}

export function usePrompt(): { items: Item[]; form: FormState; topic: number | null } {
  const topic = useStore(currentTopicId);
  const all = useStore((s) => s.items);
  const sending = useStore((s) => s.sending);
  const forms = useStore((s) => s.forms);
  const items = blockerList(all, sending, topic);
  const form = (topic !== null && forms[topic]) || initialForm();
  return { items, form, topic };
}

export function Prompt() {
  const { items, form } = usePrompt();
  const now = useNow(30000);
  const viewScript = useStore((s) => s.viewScriptId);
  const itemNote = useStore((s) => s.itemNote);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const boxRef = useRef<HTMLDivElement>(null);
  const tabsRef = useRef<HTMLDivElement>(null);
  const n = items.length;
  const idx = Math.min(form.idx, n);

  useEffect(() => {
    promptClamp();
  }, [n]);

  const wantsInput = idx < n && showsFree(items[idx], form);
  useEffect(() => {
    if (wantsInput) inputRef.current?.focus();
  }, [wantsInput, idx, form.msg]);

  useEffect(() => {
    const box = tabsRef.current;
    const on = box?.querySelector<HTMLElement>(".ptab.on");
    if (box && on) box.scrollLeft = Math.max(0, on.offsetLeft - (box.clientWidth - on.offsetWidth) / 2);
  }, [idx, n]);

  useEffect(() => {
    const a = document.activeElement;
    if (n && (!a || a === document.body || a.id === "msgbox")) boxRef.current?.focus({ preventScroll: true });
  });

  if (!n) return null;
  const lone = n === 1 && !items[0].form?.multi;
  const ready = readyAnswers(items, form);
  const cnt = ready.length + formSends(items, form).length;
  const item = idx < n ? items[idx] : null;
  const preview = previewOf(item, form);
  const tabLabels = tabLabelsOf(items);
  const tabNums = new Set(items.map((t) => (t.form ? t.form.header : TABN[t.kind]))).size < n;

  return (
    <div
      className="prompt"
      id="prompt"
      ref={boxRef}
      tabIndex={-1}
      onKeyDown={(e) => {
        if (getState().modal !== null || document.querySelector('#ac, [role="menu"], [role="dialog"]')) return;
        if (promptKey(e.nativeEvent) || e.key === "Escape") e.stopPropagation();
      }}
    >
      <div className="prh">
        {n > DROP_AT ? (
          <div className="ptabs pdropw">
            <span className="ptab on pdrop" aria-hidden="true">
              {idx < n ? `${idx + 1}/${n} ${tabLabels[idx]}` : "Review"} {"\u25BE"}
            </span>
            <select
              className="pdsel"
              aria-label="Question"
              value={idx}
              onChange={(e) => {
                promptTab(Number(e.target.value));
                e.target.blur();
              }}
            >
              {items.map((t, i) => (
                <option key={t.id} value={i}>
                  {`${i + 1}. ${tabLabels[i]}${isAnswered(t, form) ? " \u2713" : ""}`}
                </option>
              ))}
              <option value={n}>Review</option>
            </select>
          </div>
        ) : (
          <div className="ptabs" role="tablist" ref={tabsRef}>
            {items.map((t, i) => (
              <button key={t.id} className={`ptab${i === idx ? " on" : ""}`} role="tab" aria-selected={i === idx} title={t.form?.question ?? t.text} onClick={() => promptTab(i)}>
                {tabNums ? `${i + 1} ` : ""}
                {tabLabels[i]}
                {isAnswered(t, form) && (
                  <>
                    {" "}
                    <span className="okc">{"\u2713"}</span>
                  </>
                )}
              </button>
            ))}
          </div>
        )}
        <div className="prnav2">
          {!lone && n <= DROP_AT && (
            <button className={`ptab${idx === n ? " on" : ""}`} role="tab" aria-selected={idx === n} onClick={() => promptTab(n)}>
              Review
            </button>
          )}
          {item && <span className="prw">waiting {ageStr(minutesSince(item.created, now))}</span>}
          {!lone && (
            <Btn small variant="ghost" disabled={idx === 0} onClick={() => promptGo(-1)}>
              Previous
            </Btn>
          )}
          {lone ? (
            <Btn small variant="primary" disabled={!cnt} data-pr="send" onClick={() => void sendAnswers()}>
              Send
            </Btn>
          ) : idx < n ? (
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
          {item.kind === "script" ? (
            <div className="prq scr">
              <code className="prname">{scriptLabel(item).name}</code>
              <span>{scriptLabel(item).what}</span>
            </div>
          ) : (
            <p className="prq">{item.text}</p>
          )}
          <span className="prw prage">waiting {ageStr(minutesSince(item.created, now))}</span>
          {item.kind === "permission" && item.tool && diffOf(item.tool) ? (
            <DiffView tool={item.tool} />
          ) : (
            item.kind === "permission" && item.cmd?.trim() && <pre className="cmd">{item.cmd}</pre>
          )}
          {item.kind === "script" ? (
            item.run ? (
              <pre className="out">{item.run.lines.slice(-4).join("\n") || "starting..."}</pre>
            ) : (
              <>
                <div className="actions practs">
                  <Btn small variant="primary" onClick={() => void runScript(item)}>
                    {item.sudo ? "Run as root" : "Run"}
                  </Btn>
                  <Btn small onClick={() => set({ viewScriptId: viewScript === item.id ? null : item.id })}>
                    {viewScript === item.id ? "Hide script" : "View script"}
                  </Btn>
                  <Btn small variant="ghost" data-act="dismiss" onClick={() => dismissItem(item.id)}>
                    Not now
                  </Btn>
                  {item.sudo && <span className="prw">asks your password first</span>}
                </div>
                {itemNote[item.id] && <div className="fst">{itemNote[item.id]}</div>}
                {viewScript === item.id && <ScriptText item={item} />}
              </>
            )
          ) : (
            <>
              {item.form?.multi && <div className="prhint">Select all that apply</div>}
              <div className={`optwrap${preview !== undefined ? " withpv" : ""}`}>
                {!loneFree(item) && (
                <div className="opts" role={item.form?.multi ? "group" : "radiogroup"}>
                  {choicesOf(item).map((c, i) => {
                    const on = isPicked(item, form, i);
                    const kb = cursorOf(form, item) === i;
                    if (c.next)
                      return (
                        <button key="next" className={`opt${kb ? " cur" : ""}`} data-act="next" onClick={() => promptSelect(i)}>
                          <span className="optt">
                            <span className="optl">
                              <span className="optn">{i + 1}.</span>
                              {c.label}
                            </span>
                          </span>
                        </button>
                      );
                    return (
                      <button
                        key={c.label}
                        className={`opt${on ? " on" : ""}${kb ? " cur" : ""}${c.desc ? " hasd" : ""}`}
                        role={item.form?.multi ? "checkbox" : "radio"}
                        aria-checked={on}
                        onClick={() => promptSelect(i)}
                      >
                        <i className={item.form?.multi ? "cb" : "rd"} />
                        <span className="optt">
                          <span className="optl">
                            {item.form ? <span className="optn">{i + 1}.</span> : null}
                            {c.label}
                          </span>
                          {c.desc && <span className="optd">{c.desc}</span>}
                        </span>
                      </button>
                    );
                  })}
                </div>
                )}
                {preview !== undefined && <pre className="optpv">{preview || " "}</pre>}
              </div>
              {wantsInput && <FormField item={item} inputRef={inputRef} className="pfin" label="Your answer" placeholder="Your answer" value={form.answers[item.id]?.free ?? ""} />}
              {form.msg && (
                <div className="prmsg" role="status">
                  {form.msg}
                </div>
              )}
              {chatOffered(item) && (
                <button className={`opt chat${cursorOf(form, item) === choicesOf(item).length ? " cur" : ""}`} data-act="chat" onClick={() => void promptChat(item)}>
                  <span className="optt">
                    <span className="optl">Chat about this</span>
                    <span className="optd">Skip the questions and talk about them in the chat</span>
                  </span>
                </button>
              )}
              {takesComment(item) && <FormField item={item} className="pfin pcom" label="Comment" placeholder="Add a comment (optional)" value={form.answers[item.id]?.free ?? ""} />}
            </>
          )}
        </>
      ) : (
        <div className="rvl">
          {items.map((t, i) => {
            const a = t.kind === "script" ? (t.run ? "running" : "not run yet") : isAnswered(t, form) ? answerText(t, form) : "not answered";
            return (
              <button key={t.id} className={`rvr${form.rcur === i ? " cur" : ""}`} onClick={() => promptTab(i)}>
                <span className="rvq">{t.kind === "script" ? scriptLabel(t).name || t.text : t.text}</span>
                <span className={`rva${a === "not answered" || a === "not run yet" ? " none" : ""}`}>{a}</span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}

function FormField({ item, value, className, label, placeholder, inputRef }: { item: Item; value: string; className: string; label: string; placeholder: string; inputRef?: RefObject<HTMLTextAreaElement | null> }) {
  const own = useRef<HTMLTextAreaElement>(null);
  const box = inputRef ?? own;
  const fileIn = useRef<HTMLInputElement>(null);
  const attach = async (files: File[]) => {
    const topic = currentTopicId(getState());
    if (topic === null || !files.length) return;
    const pos = box.current?.selectionStart ?? value.length;
    const saved = await uploadAttachments(topic, files);
    if (!saved.length) return;
    const now = box.current?.value ?? value;
    const next = insertAt(now, Math.min(pos, now.length), mentionText(saved));
    promptFree(item.id, next.value);
    setTimeout(() => {
      box.current?.focus();
      box.current?.setSelectionRange(next.caret, next.caret);
    }, 0);
  };
  useLayoutEffect(() => {
    if (box.current) fitHeight(box.current, value, 200);
  }, [value, box]);
  return (
    <div className="pfrow">
      <textarea
        ref={box}
        rows={1}
        className={className}
        placeholder={placeholder}
        aria-label={label}
        value={value}
        onChange={(e) => promptFree(item.id, e.target.value)}
        onPaste={(e) => {
          const files = Array.from(e.clipboardData.files);
          if (files.length) {
            e.preventDefault();
            void attach(files);
            return;
          }
          if (e.clipboardData.types.includes("text/plain")) return;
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
      <button type="button" className="attachb pfat" aria-label="Attach files to the form" title="Add files (or paste, or drop them on the box)" onClick={() => fileIn.current?.click()}>
        <IconAttach />
      </button>
      <input
        ref={fileIn}
        type="file"
        multiple
        hidden
        onChange={(e) => {
          const files = Array.from(e.target.files ?? []);
          e.target.value = "";
          void attach(files);
        }}
      />
    </div>
  );
}

function previewOf(item: Item | null, form: FormState): string | undefined {
  if (!item?.form || item.form.multi) return undefined;
  const cs = choicesOf(item);
  if (!cs.some((c) => c.preview)) return undefined;
  return cs[cursorOf(form, item)]?.preview ?? "";
}

export function promptOpen(): boolean {
  const s = getState();
  return blockersOf(s, currentTopicId(s)).length > 0;
}
