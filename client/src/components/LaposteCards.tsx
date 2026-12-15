import { useEffect, useMemo, useState } from "react";
import * as api from "../api/client";
import type { Item, LapostePerson, LaposteType, LaposteView } from "../api/types";
import { adviceLine, answer, cardActions, cardTitle, laposteItems, laterChoices, sizeLabel, statusLine, topicNameFor } from "../logic/laposte";
import { isChatTopic } from "../logic/topics";
import { answerLaposte, dismissLaposte, setModal, startLapostePick, toast } from "../store/actions";
import { useCurrent } from "../store/selectors";
import { useStore } from "../store/store";
import { Btn, LinkBtn, Modal } from "./Primitives";

type Box = null | "reply" | "new" | "refuse" | "later";

function Card({ item, view }: { item: Item; view: LaposteView }) {
  const [busy, setBusy] = useState(false);
  const [box, setBox] = useState<Box>(null);
  const [text, setText] = useState("");
  const triage = view.stage === "triage";
  const acts = cardActions(view);
  const suggested = item.similar ?? view.suggested ?? null;
  const advice = triage && !view.transfer ? (view.advice ?? null) : null;
  const run = async (body: Parameters<typeof answerLaposte>[1]) => {
    setBusy(true);
    const ok = await answerLaposte(item, body);
    setBusy(false);
    if (ok) setBox(null);
  };
  const open = (b: Box) => {
    setBox(box === b ? null : b);
    setText(b === "new" ? topicNameFor(view) : "");
  };
  return (
    <div
      className="routecard lpcard"
      data-laposte={item.id}
      data-mid={view.mid}
      tabIndex={0}
      onKeyDown={(e) => {
        if (e.key !== "Enter" || e.target !== e.currentTarget || !advice || busy || box) return;
        e.preventDefault();
        void run(answer.there(advice));
      }}
    >
      <div className="lphead">
        <b>La Poste</b>
        <span>{cardTitle(view)}</span>
        {view.type && <span className="tag">{view.type}</span>}
      </div>
      {view.expired && <div className="rcsim lpexpired">Expired — Send there still delivers it</div>}
      {view.summary && <div className="rctext">{view.summary}</div>}
      {advice && (
        <div className="rcsim lpadvice" title={advice.resume ? "La Poste could not resume the old conversation; this topic took its place. Enter on the card sends it there." : "Haiku's suggestion. Enter on the card sends it there."}>
          {adviceLine(advice)}
        </div>
      )}
      <pre className="rcbody">{view.body}</pre>
      {view.attachments.length > 0 && (
        <ul className="lpatt" aria-label="Attachments">
          {view.attachments.map((a) => (
            <li key={a.name}>
              {a.name} <span>{sizeLabel(a.bytes)}</span>
            </li>
          ))}
        </ul>
      )}
      {view.replies.map((r, i) => (
        <div key={i} className="lpreply">
          You replied: {r}
        </div>
      ))}
      {view.transfer && (
        <div className="rcsim">
          A conversation transfer: accept it in a terminal with <code>laposte deliver {view.short}</code>
        </div>
      )}
      {box && (
        <div className="lpbox">
          {box === "later" ? (
            <div className="rcacts" role="group" aria-label="Come back">
              {laterChoices(new Date()).map((c) => (
                <Btn key={c.label} small data-act="lp-later-at" loading={busy} onClick={() => void run(answer.later(c.until, c.label))}>
                  {c.label}
                </Btn>
              ))}
              <LinkBtn onClick={() => setBox(null)}>Cancel</LinkBtn>
            </div>
          ) : box === "refuse" ? (
            <input
              className="rcedit lpname"
              aria-label="Reason for refusing"
              placeholder="Reason the sender sees (optional)"
              value={text}
              autoFocus
              onChange={(e) => setText(e.target.value)}
              onKeyDown={(e) => {
                if (e.key !== "Enter" || busy) return;
                e.preventDefault();
                void run(answer.refuse(text));
              }}
            />
          ) : box === "reply" ? (
            <textarea className="rcedit" aria-label="Reply" placeholder="Your reply to the sender" value={text} autoFocus onChange={(e) => setText(e.target.value)} />
          ) : (
            <input className="rcedit lpname" aria-label="New topic name" value={text} autoFocus onChange={(e) => setText(e.target.value)} />
          )}
          {box !== "later" && (
          <div className="rcacts">
            {box === "refuse" ? (
              <Btn variant="primary" small data-act="lp-refuse-send" loading={busy} onClick={() => void run(answer.refuse(text))}>
                Refuse
              </Btn>
            ) : (
            <Btn variant="primary" small data-act={box === "reply" ? "lp-reply-send" : "lp-new-send"} disabled={!text.trim()} loading={busy} onClick={() => void run(box === "reply" ? answer.reply(text) : answer.newTopic(text))}>
              {box === "reply" ? "Send reply" : "Create and send"}
            </Btn>
            )}
            <LinkBtn onClick={() => setBox(null)}>Cancel</LinkBtn>
          </div>
          )}
        </div>
      )}
      {!box && (
        <div className="rcacts">
          {advice && (
            <Btn variant="primary" data-act="lp-there" loading={busy} onClick={() => void run(answer.there(advice))}>
              Send there
            </Btn>
          )}
          {triage && !view.transfer && !advice && suggested && (
            <Btn variant="primary" data-act="lp-send" loading={busy} onClick={() => void run(answer.send(suggested.topic_id))}>
              Send to {suggested.name}
            </Btn>
          )}
          {triage && !view.transfer && (
            <LinkBtn data-act="lp-other" disabled={busy} onClick={() => startLapostePick(item)}>
              {advice || suggested ? "Other topic…" : "Send to a topic…"}
            </LinkBtn>
          )}
          {triage && !view.transfer && (
            <LinkBtn data-act="lp-new" disabled={busy} onClick={() => open("new")}>
              New topic
            </LinkBtn>
          )}
          {triage && (
            <LinkBtn data-act="lp-later" disabled={busy} title="Pick when it comes back" onClick={() => open("later")}>
              Later
            </LinkBtn>
          )}
          {acts.refuse && (
            <LinkBtn data-act="lp-refuse" disabled={busy} title="The sender sees your reason" onClick={() => open("refuse")}>
              Refuse…
            </LinkBtn>
          )}
          {!triage && (
            <Btn variant="primary" data-act="lp-agent" loading={busy} title="Passes the message to this topic's agent, labelled as sent by Nier" onClick={() => void run(answer.agent())}>
              Send to the agent
            </Btn>
          )}
          <LinkBtn data-act="lp-reply" disabled={busy} onClick={() => open("reply")}>
            Reply…
          </LinkBtn>
          {acts.dismiss && (
            <LinkBtn data-act="lp-dismiss" disabled={busy} onClick={() => void dismissLaposte(item)}>
              Dismiss
            </LinkBtn>
          )}
        </div>
      )}
    </div>
  );
}

export function LaposteCards({ topic }: { topic: number | null }) {
  const items = useStore((s) => s.items);
  const status = useStore((s) => s.laposte);
  const chat = useStore((s) => s.topics.some((t) => t.id === topic && isChatTopic(t)));
  const list = useMemo(() => laposteItems(items, topic), [items, topic]);
  const line = chat ? statusLine(status) : null;
  if (!list.length && !line) return null;
  return (
    <div className="routecards" id="lpcards">
      {line && (
        <div className="lpstatus" id="lpstatus" title={status?.detail ?? undefined}>
          {line}
        </div>
      )}
      {list.map((i) => i.laposte && <Card key={i.id} item={i} view={i.laposte} />)}
    </div>
  );
}

export function LaposteSend() {
  const cur = useCurrent();
  const [people, setPeople] = useState<LapostePerson[]>([]);
  const [to, setTo] = useState("");
  const [type, setType] = useState<LaposteType>("question");
  const [body, setBody] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    api.lapostePeople().then(setPeople).catch((e: Error) => setError(e.message));
  }, []);
  if (!cur) return null;
  const send = async () => {
    setBusy(true);
    setError("");
    try {
      const out = await api.laposteSend(cur.topic.id, to.trim(), type, body.trim());
      toast(`Sent to ${out.to} (${out.short})`);
      setModal(null);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal id="lpsend" onClose={() => setModal(null)}>
      <div className="mbox info">
        <div className="swg">La Poste message from {cur.topic.name}</div>
        <div className="ibody">
          <label>
            To
            <input id="lpTo" list="lpPeople" value={to} aria-label="To" placeholder="mathieu, mathieu@laptop, #team or moi" onChange={(e) => setTo(e.target.value)} />
            <datalist id="lpPeople">
              <option value="moi">you, on your other machines</option>
              {people
                .filter((p) => !p.you)
                .flatMap((p) => [p.address, ...p.machines.map((m) => `${p.address}@${m}`)].map((a) => ({ a, label: p.name })))
                .map((o) => (
                  <option key={o.a} value={o.a}>
                    {o.label}
                  </option>
                ))}
            </datalist>
          </label>
          <label>
            Type
            <select id="lpType" aria-label="Type" value={type} onChange={(e) => setType(e.target.value as LaposteType)}>
              <option value="question">Question</option>
              <option value="info">Info</option>
              <option value="action">Action</option>
            </select>
          </label>
          <textarea id="lpBody" aria-label="Message" placeholder="The answer comes back to this topic" value={body} onChange={(e) => setBody(e.target.value)} />
          {error && <p className="note bad">{error}</p>}
        </div>
        <div className="acts iacts">
          <Btn small variant="ghost" onClick={() => setModal(null)}>
            Cancel
          </Btn>
          <Btn small variant="primary" id="lpSendBtn" disabled={!to.trim() || !body.trim()} loading={busy} onClick={() => void send()}>
            Send
          </Btn>
        </div>
      </div>
    </Modal>
  );
}
