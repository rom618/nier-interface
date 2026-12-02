import type { Held } from "../api/types";
import { useStore } from "../store/store";

const NONE: Held[] = [];

export function HeldList({ thread }: { thread: number }) {
  const held = useStore((s) => s.held[thread] ?? NONE);
  const hold = useStore((s) => !!s.hold[thread]);
  if (!held.length) return null;
  return (
    <div className="held" id="held">
      {held.map((h, i) => (
        <div className="msg user held-msg" key={h.id} data-held={h.id}>
          <div className="bubble held-bubble">{h.text}</div>
          <div className="stamp">
            queued, sent when the agent finishes
            {hold && i === held.length - 1 && ", Up to edit"}
            , Ctrl Enter to send now
          </div>
        </div>
      ))}
    </div>
  );
}
