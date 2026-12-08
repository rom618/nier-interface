import { ageStr, minutesSince } from "../logic/format";
import { letterKeys } from "../logic/keys";
import { pickText, rowChoices } from "../logic/outbox";
import { findThread } from "../logic/threads";
import { scriptLabel } from "../logic/topics";
import { pickedCount } from "../logic/triage";
import { openTopic, setModal, triBack, triDismiss, triPick, triRun, triSend, triSkip } from "../store/actions";
import { set, useStore } from "../store/store";
import { KindIcon } from "./Icon";
import { ScriptText } from "./ScriptText";
import { Btn, LinkBtn, Modal, useNow } from "./Primitives";

const inlineKinds = ["check", "decision", "proposal", "later"];

export function Triage() {
  const tri = useStore((s) => s.triage);
  const items = useStore((s) => s.items);
  const picks = useStore((s) => s.picks);
  const topics = useStore((s) => s.topics);
  const viewId = useStore((s) => s.viewScriptId);
  const now = useNow(30000);
  const close = () => {
    set({ triage: null });
    setModal(null);
  };
  if (!tri) return null;
  const list = tri.queue.map((id) => items.find((t) => t.id === id)).filter((t): t is NonNullable<typeof t> => !!t);
  if (!list.length) return null;

  if (tri.review) {
    const picked = pickedCount(tri, picks);
    return (
      <Modal id="tri" onClose={close}>
        <div className="mbox" id="trib">
          <div className="trd">
            <div className="trh">
              <span>Review</span>
            </div>
            <div className="rvl">
              {list.map((t) => (
                <div className="rvr" key={t.id}>
                  <span>
                    {topics.find((x) => x.id === t.topic_id)?.name}: {t.kind === "script" ? scriptLabel(t).name || t.text : t.text}
                  </span>
                  <span className="rva">{picks[t.id] ? pickText(picks[t.id]) : t.run ? "running" : "not answered"}</span>
                </div>
              ))}
            </div>
            <div className="prnav">
              <Btn variant="ghost" onClick={triBack}>
                Back
              </Btn>
              <Btn variant="primary" disabled={!picked} onClick={() => void triSend()}>
                Send {picked || ""}
              </Btn>
            </div>
          </div>
        </div>
      </Modal>
    );
  }

  const t = list[Math.min(tri.i, list.length - 1)];
  const topic = topics.find((x) => x.id === t.topic_id);
  const th = findThread(topics, t.thread_id);
  const script = t.kind === "script";
  const short = inlineKinds.includes(t.kind) && t.text.length <= 34;
  const ch = script ? [] : rowChoices(t);
  const lk = letterKeys(ch.map((c) => c.label));
  const pickedHere = picks[t.id]?.label;

  return (
    <Modal id="tri" onClose={close}>
      <div className="mbox" id="trib">
        <div className="trd">
          <div className="trh">
            <button className="th" onClick={() => { close(); if (topic) openTopic(topic.id); }}>
              {topic?.name}
            </button>
            <span>
              {tri.i + 1} of {list.length}, waiting {ageStr(minutesSince(t.created, now))}
            </span>
          </div>
          <blockquote className="trq">{th?.thread.last_line ?? ""}</blockquote>
          <p className="trt">
            <span className="ki">
              <KindIcon kind={t.kind} />
            </span>
            <span className="trx">
              {script ? (
                <>
                  <b>{scriptLabel(t).name}</b> {scriptLabel(t).what}
                </>
              ) : (
                t.text
              )}
            </span>
            {short && (
              <span className="acts">
                {ch.map((c, i) => (
                  <Btn key={c.label} small selected={pickedHere === c.label} onClick={() => triPick(i)}>
                    {c.label} <kbd>{lk[i]}</kbd>
                  </Btn>
                ))}
              </span>
            )}
          </p>
          {script && viewId === t.id && <ScriptText item={t} />}
          {t.kind === "permission" && <pre className="cmd">{t.cmd}</pre>}
          {!short && (
            <div className="actions">
              {script ? (
                <>
                  <Btn variant="primary" onClick={() => void triRun()}>
                    {t.sudo ? "Run, asks your password" : "Run"} <kbd>r</kbd>
                  </Btn>
                  <LinkBtn onClick={() => set({ viewScriptId: viewId === t.id ? null : t.id })}>view script</LinkBtn>
                  <LinkBtn data-act="dismiss" onClick={triDismiss}>Not now</LinkBtn>
                </>
              ) : (
                ch.map((c, i) => (
                  <Btn key={c.label} variant={i === 0 ? "primary" : "plain"} selected={pickedHere === c.label} onClick={() => triPick(i)}>
                    {c.label} <kbd>{lk[i]}</kbd>
                  </Btn>
                ))
              )}
            </div>
          )}
          <div className="prnav">
            <Btn variant="ghost" disabled={tri.i === 0} onClick={triBack}>
              Back
            </Btn>
            <Btn variant="ghost" onClick={triSkip}>
              Skip <kbd>s</kbd>
            </Btn>
          </div>
        </div>
      </div>
    </Modal>
  );
}
