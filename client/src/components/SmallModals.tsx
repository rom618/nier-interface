import { useEffect, useRef, useState } from "react";
import { type RewindTarget, rewindTargets, userMessages } from "../logic/events";
import { renameThread, rewindTo, setModal } from "../store/actions";
import { useCurrent, useCurrentEvents } from "../store/selectors";
import { useStore } from "../store/store";

import { Btn, Modal } from "./Primitives";

const fill = (text: string) => {
  setModal(null);
  window.dispatchEvent(new CustomEvent("nier-fill-composer", { detail: text }));
};

export function HistorySearch() {
  const events = useCurrentEvents();
  const [q, setQ] = useState("");
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => input.current?.focus(), []);
  const all = userMessages(events).reverse();
  const list = all.filter((h) => !q.trim() || h.toLowerCase().includes(q.trim().toLowerCase()));
  return (
    <Modal id="hs" onClose={() => setModal(null)}>
      <div className="mbox">
        <input
          ref={input}
          id="hsq"
          type="search"
          placeholder="Search message history"
          aria-label="Search history"
          autoComplete="off"
          value={q}
          onChange={(e) => setQ(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && list[0] !== undefined) fill(list[0]);
          }}
        />
        <div className="swres" id="hsres">
          {list.length ? (
            list.map((h, i) => (
              <button key={i} className="swopen hsr" onClick={() => fill(h)}>
                <span>{h}</span>
              </button>
            ))
          ) : (
            <div className="swg">No match</div>
          )}
        </div>
      </div>
    </Modal>
  );
}

export function Rewind() {
  const events = useCurrentEvents();
  const targets = rewindTargets(events);
  const start = useStore((s) => s.rewindPick);
  const [pick, setPick] = useState<{ target: RewindTarget; hidden: number } | null>(null);
  const [busy, setBusy] = useState(false);
  const choose = async (target: RewindTarget) => {
    setBusy(true);
    const out = await rewindTo(target.id, true);
    setBusy(false);
    if (out) setPick({ target, hidden: out.hidden });
  };
  useEffect(() => {
    const t = start === null ? undefined : targets.find((x) => x.id === start);
    if (t) void choose(t);
  }, [start]);
  const restore = async () => {
    if (!pick) return;
    setBusy(true);
    const out = await rewindTo(pick.target.id, false);
    setBusy(false);
    if (out) pick.target.app ? setModal(null) : fill(out.text || pick.target.text);
  };
  return (
    <Modal id="rw" onClose={() => setModal(null)}>
      <div className="mbox">
        <div className="swg" style={{ padding: "var(--space-4) var(--space-5) 0" }}>
          Rewind to a message
        </div>
        {pick ? (
          <div className="rwc" id="rwc">
            <p className="rwq">{pick.target.text}</p>
            <p>
              Restore the conversation to before this message ({pick.hidden} later message{pick.hidden === 1 ? "" : "s"} leave it)
            </p>
            <div className="rwb">
              <Btn variant="primary" loading={busy} onClick={() => void restore()}>
                Restore
              </Btn>
              {!pick.target.app && <Btn onClick={() => fill(pick.target.text)}>Copy to box</Btn>}
              <Btn onClick={() => setPick(null)}>Never mind</Btn>
            </div>
          </div>
        ) : (
          <div className="swres" id="rwres">
            {targets.length ? (
              targets.map((t) => (
                <button key={t.id} className="swopen hsr" disabled={busy} onClick={() => void choose(t)}>
                  <span>{t.text}</span>
                </button>
              ))
            ) : (
              <div className="swg">Nothing to rewind to</div>
            )}
          </div>
        )}
      </div>
    </Modal>
  );
}

export function RenameThread() {
  const cur = useCurrent();
  const [title, setTitle] = useState(cur?.thread.title ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => input.current?.select(), []);
  if (!cur) return null;
  const save = async () => {
    setBusy(true);
    setError("");
    const err = await renameThread(cur.thread.id, title);
    setBusy(false);
    if (err) setError(err);
  };
  return (
    <Modal id="rnt" onClose={() => setModal(null)}>
      <div className="mbox info">
        <div className="swg">Rename thread, {cur.topic.name}</div>
        <div className="ibody">
          <label>
            Title
            <input
              ref={input}
              id="rntTitle"
              value={title}
              aria-label="Thread title"
              maxLength={100}
              onChange={(e) => setTitle(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && title.trim()) void save();
              }}
            />
          </label>
          {error && <p className="note bad">{error}</p>}
        </div>
        <div className="acts iacts">
          <Btn small variant="ghost" onClick={() => setModal(null)}>
            Cancel
          </Btn>
          <Btn small variant="primary" id="rntSave" disabled={!title.trim()} loading={busy} onClick={() => void save()}>
            Rename
          </Btn>
        </div>
      </div>
    </Modal>
  );
}
