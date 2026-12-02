import { useEffect } from "react";
import { setModal, toast } from "../store/actions";
import { set, useStore } from "../store/store";
import { Modal } from "./Primitives";

export function SideAnswer() {
  const side = useStore((s) => s.side);
  const answer = side?.answer;

  useEffect(() => {
    const on = (e: KeyboardEvent) => {
      if (e.key === " " || e.key === "Enter") {
        e.preventDefault();
        e.stopPropagation();
        close();
      } else if ((e.key === "c" || e.key === "C") && !e.ctrlKey && !e.metaKey && !e.altKey && answer) {
        e.preventDefault();
        e.stopPropagation();
        void navigator.clipboard?.writeText(answer).then(
          () => toast("Copied"),
          () => toast("Could not copy"),
        );
      }
    };
    window.addEventListener("keydown", on, true);
    return () => window.removeEventListener("keydown", on, true);
  }, [answer]);

  if (!side) return null;
  return (
    <Modal id="side" className="sheet" onClose={close}>
      <div className="mbox">
        <div className="btwbox">
          <div className="btwq">/btw {side.question}</div>
          {side.error ? (
            <div className="btwa bad" id="btwError">{side.error}</div>
          ) : answer === undefined ? (
            <div id="btwSpin">
              <i className="spin" /> Thinking
            </div>
          ) : (
            <div className="btwa" id="btwAnswer">{answer}</div>
          )}
          <div className="btwq">Esc, Space or Enter to close{answer ? ", c to copy" : ""}</div>
        </div>
      </div>
    </Modal>
  );
}

function close() {
  set({ side: null });
  setModal(null);
}
