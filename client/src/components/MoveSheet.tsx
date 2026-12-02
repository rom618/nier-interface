import { useState } from "react";
import { applyMove, setModal } from "../store/actions";
import { useStore } from "../store/store";
import { Btn, Modal } from "./Primitives";

export function MoveSheet() {
  const mv = useStore((s) => s.move);
  const [busy, setBusy] = useState(false);
  if (!mv) return null;
  const apply = async () => {
    setBusy(true);
    await applyMove();
    setBusy(false);
  };
  return (
    <Modal id="mv" onClose={() => setModal(null)}>
      <div className="mbox">
        <div className="swg" style={{ padding: "var(--space-4) var(--space-5) 0" }}>
          Move to {mv.topicName}
        </div>
        <div className="rwc" id="mvc">
          <p>{mv.out.summary}</p>
          {mv.out.plan.length > 0 && (
            <ul className="mvplan">
              {mv.out.plan.map((l, i) => (
                <li key={i}>{l}</li>
              ))}
            </ul>
          )}
          {mv.out.hint && <p className="prev">{mv.out.hint}</p>}
          <div className="rwb">
            <Btn variant="primary" id="mvApply" loading={busy} onClick={() => void apply()}>
              Apply
            </Btn>
            <Btn id="mvCancel" onClick={() => setModal(null)}>
              Never mind
            </Btn>
          </div>
        </div>
      </div>
    </Modal>
  );
}
