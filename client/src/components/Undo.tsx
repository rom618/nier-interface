import { useState } from "react";
import * as api from "../api/client";
import { Btn, LinkBtn } from "./Primitives";

function msg(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export function UndoControl({ id, onDone }: { id: number; onDone: () => void }) {
  const [plan, setPlan] = useState<string[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const preview = async () => {
    setBusy(true);
    setError("");
    try {
      const out = await api.undoApplied(id, true);
      if (!out.undone && out.hint) setError(out.hint);
      else setPlan(out.changes);
    } catch (e) {
      setError(msg(e));
    }
    setBusy(false);
  };

  const confirm = async () => {
    setBusy(true);
    setError("");
    try {
      await api.undoApplied(id, false);
      setPlan(null);
      onDone();
    } catch (e) {
      setError(msg(e));
    }
    setBusy(false);
  };

  return (
    <div className="undo" data-undo={id}>
      {plan === null ? (
        <Btn small data-act="undo" loading={busy} onClick={() => void preview()}>
          Undo
        </Btn>
      ) : (
        <div className="uplan">
          <ul>
            {plan.length ? plan.map((c, i) => <li key={i}>{c}</li>) : <li>Nothing to change</li>}
          </ul>
          <div className="acts">
            <Btn small variant="primary" data-act="undo-confirm" loading={busy} onClick={() => void confirm()}>
              Confirm undo
            </Btn>
            <LinkBtn onClick={() => setPlan(null)}>Cancel</LinkBtn>
          </div>
        </div>
      )}
      {error && <p className="note bad">{error}</p>}
    </div>
  );
}
