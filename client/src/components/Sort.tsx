import { useCallback, useEffect, useState } from "react";
import * as api from "../api/client";
import type { ProposalView } from "../api/types";
import { refresh } from "../store/actions";
import { set } from "../store/store";
import { Btn, IconBtn, LinkBtn } from "./Primitives";
import { IconLeft } from "./Icon";

export const SORT_ACTIONS = ["area", "thread_of", "task", "archive", "merge_into", "rename"] as const;

const TITLES: Record<string, string> = {
  area: "Areas",
  thread_of: "Threads of an area",
  task: "Tasks",
  archive: "Archive",
  merge_into: "Merge into",
  rename: "Rename",
};

const NEEDS_TARGET = ["thread_of", "merge_into", "rename"];

export function groupProposals(list: ProposalView[]): { action: string; items: ProposalView[] }[] {
  return SORT_ACTIONS.map((action) => ({ action, items: list.filter((p) => p.action === action) })).filter((g) => g.items.length);
}

export function canAccept(action: string, target: string): boolean {
  return !NEEDS_TARGET.includes(action) || target.trim().length > 0;
}

function Row({ p, onDone, onError }: { p: ProposalView; onDone: () => void; onError: (m: string) => void }) {
  const [editing, setEditing] = useState(false);
  const [action, setAction] = useState(p.action);
  const [target, setTarget] = useState(p.target ?? "");
  const [busy, setBusy] = useState(false);
  const run = async (fn: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await fn();
      onDone();
    } catch (e) {
      onError(e instanceof Error ? e.message : String(e));
      setBusy(false);
    }
  };
  const accept = () => run(() => api.acceptProposal(p.id, editing ? { action, target: NEEDS_TARGET.includes(action) ? target.trim() : null } : {}));
  return (
    <div className="sortr" data-id={p.id}>
      <div className="sl1">
        <b>{p.topic}</b>
        {p.target && !editing && <span className="tag">{p.target}</span>}
      </div>
      <div className="why">{p.reason}</div>
      {editing && (
        <div className="edit">
          <select aria-label="Action" value={action} onChange={(e) => setAction(e.target.value)}>
            {SORT_ACTIONS.map((a) => (
              <option key={a} value={a}>
                {TITLES[a]}
              </option>
            ))}
          </select>
          {NEEDS_TARGET.includes(action) && <input aria-label="Target" placeholder="Target" value={target} onChange={(e) => setTarget(e.target.value)} />}
        </div>
      )}
      <div className="acts">
        <Btn small variant="primary" disabled={busy || !canAccept(editing ? action : p.action, editing ? target : (p.target ?? ""))} loading={busy} data-act="accept" onClick={() => void accept()}>
          Accept
        </Btn>
        <LinkBtn onClick={() => setEditing(!editing)}>{editing ? "Cancel edit" : "Edit"}</LinkBtn>
        <Btn small variant="ghost" disabled={busy} data-act="refuse" onClick={() => void run(() => api.refuseProposal(p.id))}>
          Refuse
        </Btn>
      </div>
    </div>
  );
}

export function Sort() {
  const [list, setList] = useState<ProposalView[] | null>(null);
  const [note, setNote] = useState("");
  const load = useCallback(() => {
    api
      .listProposals("pending")
      .then(setList)
      .catch((e: unknown) => setNote(e instanceof Error ? e.message : String(e)));
  }, []);
  useEffect(load, [load]);
  const done = () => {
    load();
    void refresh();
  };
  const propose = async () => {
    setNote("");
    try {
      await api.proposeSort();
      setNote("Looking at your topics, proposals appear here");
    } catch (e) {
      setNote(e instanceof api.ApiError && e.status === 409 ? "A run is still going" : e instanceof Error ? e.message : String(e));
    }
  };
  const acceptAll = async (items: ProposalView[]) => {
    for (const p of items) {
      try {
        await api.acceptProposal(p.id, {});
      } catch (e) {
        setNote(`${p.topic}: ${e instanceof Error ? e.message : String(e)}`);
      }
    }
    done();
  };
  const groups = groupProposals(list ?? []);
  return (
    <section className="view page" id="v-sort">
      <div className="pin">
        <div className="phead">
          <div className="sorth">
            <IconBtn id="sortBack" aria-label="Back" onClick={() => set({ view: "chat" })}>
              <IconLeft />
            </IconBtn>
            <h2>Sort</h2>
          </div>
          <Btn small onClick={() => void propose()}>
            Propose
          </Btn>
        </div>
        {note && <p className="note">{note}</p>}
        {list && !groups.length && <p className="note">Nothing to sort.</p>}
        {groups.map((g) => (
          <div className="sortg" key={g.action} data-group={g.action}>
            <div className="sorth">
              <h3>{TITLES[g.action]}</h3>
              <Btn small data-act="accept-all" onClick={() => void acceptAll(g.items)}>
                Accept all ({g.items.length})
              </Btn>
            </div>
            {g.items.map((p) => (
              <Row key={p.id} p={p} onDone={done} onError={setNote} />
            ))}
          </div>
        ))}
      </div>
    </section>
  );
}
