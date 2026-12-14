import { useEffect, useState } from "react";
import { getPermissions } from "../api/client";
import type { PermMode, PermRule } from "../api/types";
import { chooseMode, removeRule, setModal } from "../store/actions";
import { useCurrent } from "../store/selectors";
import { Btn, Modal } from "./Primitives";

const MODES: PermMode[] = ["default", "accept edits", "plan", "auto"];

export function PermPanel() {
  const cur = useCurrent();
  const topic = cur?.topic.id;
  const [rules, setRules] = useState<PermRule[] | null>(null);
  const [mode, setMode] = useState<PermMode | null>(null);
  const [note, setNote] = useState("");
  const [err, setErr] = useState("");

  useEffect(() => {
    if (topic === undefined) return;
    let alive = true;
    getPermissions(topic)
      .then((v) => {
        if (!alive) return;
        setRules(v.rules);
        setMode(v.mode);
      })
      .catch((e) => alive && setErr(e instanceof Error ? e.message : String(e)));
    return () => {
      alive = false;
    };
  }, [topic]);

  if (!cur || topic === undefined) return null;
  const shown = mode ?? cur.topic.perm_mode;
  return (
    <Modal id="perms" className="sheet" onClose={() => setModal(null)}>
      <div className="mbox">
        <div className="metam permm">
          <h3>Permission mode</h3>
          <div className="seg" role="radiogroup" aria-label="Permission mode">
            {MODES.map((x) => (
              <button
                key={x}
                type="button"
                role="radio"
                aria-checked={shown === x}
                aria-pressed={shown === x}
                data-mode={x}
                onClick={() => {
                  setMode(x);
                  chooseMode(x);
                }}
              >
                {x}
              </button>
            ))}
          </div>
          <h3>Rules you allowed always</h3>
          {err && <div className="mnote">{err}</div>}
          {rules && !rules.length && <div className="swg">No saved rules</div>}
          {rules?.map((r) => (
            <div className="prr" key={r.id} data-rule={r.id}>
              <code>{r.rule}</code>
              <Btn
                small
                variant="ghost"
                data-act="remove-rule"
                onClick={async () => {
                  const applies = await removeRule(topic, r.id);
                  if (applies === null) return;
                  setRules((l) => (l ?? []).filter((x) => x.id !== r.id));
                  setNote(applies === "now" ? "Removed, applies now" : applies === "next_start" ? "Removed, applies at the next start" : "Removed, applies after the current turn");
                }}
              >
                Remove
              </Btn>
            </div>
          ))}
          {note && <div className="mnote" id="permNote">{note}</div>}
        </div>
      </div>
    </Modal>
  );
}
