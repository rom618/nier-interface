import { useEffect, useRef } from "react";
import type { Held } from "../../api/types";
import { expandLabels } from "../../logic/attach";
import { drafts, recallList } from "../../logic/drafts";
import { replaceEmoji } from "../../logic/emoji";
import { autoNotice, engineLabel } from "../../logic/engines";
import { userMessages } from "../../logic/events";
import { isUltrathink } from "../../logic/keys";
import { expandPastes } from "../../logic/paste";
import { cycleMode, openAgents, openWaitItem, releaseHeldForms, sendComposer } from "../../store/actions";
import { findThread } from "../../logic/threads";
import { useCaps, useCurrent, useCurrentAgents, useFormsElsewhere } from "../../store/selectors";
import { set, useStore } from "../../store/store";
import { IconAttach, IconSend } from "../Icon";
import { MetaChip } from "../MetaMenu";
import { Outbox } from "../Rail";
import { Prompt, usePrompt } from "../Prompt";
import { PastedChips } from "./PastedChips";
import { type Ac, useAutocomplete } from "./useAutocomplete";
import { useAttachments } from "./useAttachments";
import { useComposerKeys } from "./useComposerKeys";
import { loadLabels, loadPastes, useDraft } from "./useDraft";

const NO_HELD: Held[] = [];

function FormElsewhere() {
  const list = useFormsElsewhere();
  const topics = useStore((s) => s.topics);
  if (!list.length) return null;
  const ids = [...new Set(list.map((i) => i.thread_id))];
  const names = ids.map((id) => findThread(topics, id)!.thread.title);
  const text = ids.length === 1 ? `Question waiting in ${names[0]}` : `Questions waiting in ${names[0]} and ${ids.length - 1} more`;
  return (
    <div className="sysline" id="formElsewhere">
      <button type="button" title={`${names.join(", ")} · click to open`} onClick={() => openWaitItem(list[0])}>
        {text}
      </button>
    </div>
  );
}

function AcList({ ac, pick }: { ac: Ac; pick: (i: number) => void }) {
  return (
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
  );
}

interface MetaProps {
  mode: string;
  shell: boolean;
  detail: boolean;
  stashed: boolean;
  ultra: boolean;
  jumpArmed: boolean;
}

function ComposerMeta({ mode, shell, detail, stashed, ultra, jumpArmed }: MetaProps) {
  const cur = useCurrent();
  const caps = useCaps();
  const engines = useStore((s) => s.engines);
  const agents = useCurrentAgents();
  const running = agents.filter((a) => a.state === "running").length;
  return (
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
      <span id="ultraTag" hidden={!ultra}>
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
  );
}

export function Composer() {
  const cur = useCurrent();
  const events = useStore((s) => (s.current === null ? undefined : s.events[s.current]));
  const shell = useStore((s) => s.shell);
  const commands = useStore((s) => (s.current === null ? undefined : s.commands[s.current]));
  const detail = useStore((s) => s.detail);
  const agents = useCurrentAgents();
  const caps = useCaps();
  const heldList = useStore((s) => (s.current === null ? NO_HELD : s.held[s.current] ?? NO_HELD));
  const readOnly = useStore((s) => s.readOnly);
  const ta = useRef<HTMLTextAreaElement>(null);
  const threadId = cur?.thread.id ?? null;
  const topicId = cur?.topic.id ?? null;
  const asking = usePrompt().items.length > 0;
  useEffect(() => {
    const timer = setInterval(releaseHeldForms, 500);
    return () => clearInterval(timer);
  }, []);
  useEffect(() => {
    if (asking && document.activeElement === ta.current) ta.current?.blur();
  }, [asking]);
  const draft = useDraft(threadId, ta);
  const { value, setValue, stashed, setStashed, hist } = draft;
  const { ac, setAc, updateAc, pick } = useAutocomplete({ ta, threadId, topicId, shell, commands, caps, value, setValue });
  const att = useAttachments({ ta, threadId, topicId, shell, value, setValue });
  const history = recallList(userMessages(events ?? []), drafts.cleared(threadId));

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

  const { onKeyDown, jumpArmed } = useComposerKeys({
    ta,
    threadId,
    shell,
    canJump: caps.has("jump"),
    heldList,
    hasAgents: agents.length > 0,
    history,
    ac,
    setAc,
    pick,
    submit,
    draft,
  });

  if (readOnly) {
    return (
      <div className="composer ro">
        <FormElsewhere />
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
      <FormElsewhere />
      <Prompt />
      <ComposerMeta mode={cur?.topic.perm_mode ?? "auto"} shell={shell} detail={detail} stashed={stashed} ultra={isUltrathink(value)} jumpArmed={jumpArmed} />
      <div className="cbw">
        {ac && <AcList ac={ac} pick={pick} />}
        {!shell && <PastedChips value={value} pastes={loadPastes(threadId)} onChange={(v) => setValue(v, true)} />}
        <div className={`cbox${shell ? " shell" : ""}`} id="cbox">
          {shell && (
            <span className="shmark" aria-hidden="true">
              !
            </span>
          )}
          {!shell && (
            <>
              <button type="button" className="attachb" id="attachBtn" aria-label="Add files" title="Add files (or paste, or drop them on the box)" onClick={() => att.fileIn.current?.click()}>
                <IconAttach />
              </button>
              <input ref={att.fileIn} id="attachIn" type="file" multiple hidden onChange={(e) => att.pickFiles(e.target)} />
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
            onClick={att.onClick}
            onPaste={att.onPaste}
            onDragOver={att.onDragOver}
            onDrop={att.onDrop}
          />
          <button className="send" id="send" aria-label="Send" onClick={() => submit(value)}>
            <IconSend />
          </button>
        </div>
      </div>
    </div>
  );
}
