import { setModal, showSort } from "../store/actions";
import { Modal } from "./Primitives";

const NIER: [string, string][] = [
  ["1 - 0", "Jump to slot 1-10 (0 is slot 10), outside the composer"],
  ["Shift 1 - 0", "Jump to slot 11-20. An empty slot opens the topic switcher to choose what goes there"],
  ["Alt 1 - 0", "Jump to slot 1-10 from anywhere, also while typing or with a window open"],
  ["Alt Shift 1 - 0", "The same for slots 11-20"],
  ["Ctrl 1 - 0", "Move the open topic to slot 1-10 (swaps with the topic there) and pin it"],
  ["Ctrl Shift 1 - 0", "The same for slots 11-20"],
  ["Up Down", "In a question: move between choices"],
  ["Space, Enter", "In a question: select the choice (nothing is sent yet)"],
  ["Left Right, Tab", "In a question: previous or next question, then Review"],
  ["Ctrl Enter", "Send all answers"],
  ["Ctrl K, g", "Switch to any topic, pin it to a slot. In the composer Ctrl K kills to end of line, as in Claude Code"],
  ["t", "Go through what other topics block on you, one at a time, then review and send"],
  ["j k", "Move through the rail rows. Enter expands, a letter key picks a choice"],
  ["Alt", "Hold to show the slot numbers"],
];

const CC: [string, string][] = [
  ["Enter", "Send. Shift+Enter adds a line"],
  ["Esc", "Closes a menu or window, leaves an agent view, denies a permission or clears a question's pick, interrupts while working (your text stays), leaves shell mode, else leaves the composer"],
  ["Esc Esc", "Idle with text: clear the box. Idle and empty: rewind the conversation to before an earlier message"],
  ["Up", "Recall previous messages"],
  ["Shift Tab", "Cycle permission mode. The default is auto and nothing is shown for it; any other mode shows a small label by the composer"],
  ["/permissions", "Set it by command, for example /permissions plan"],
  ["/", "Commands at line start: model, compact, clear, agents and more"],
  ["@", "Mention a file of the topic folder"],
  ["!", "At line start: shell mode"],
  ["Left", "With an empty composer: browse sub-agents"],
  ["Ctrl O", "Detailed transcript"],
  ["Ctrl F", "Search message history"],
  ["Ctrl T", "The agent's own task list"],
  ["Ctrl B", "Send the running command to the background"],
];

export function Help() {
  const close = () => setModal(null);
  return (
    <Modal id="help" onClose={close}>
      <div className="mbox">
        <div className="help">
          <h2>Nier</h2>
          {NIER.map(([k, t]) => (
            <div className="kr" key={k}>
              <kbd>{k}</kbd>
              <span>{t}</span>
            </div>
          ))}
          <div className="kr">
            <button type="button" className="lnk" id="helpSort" onClick={showSort}>
              Sort topics
            </button>
            <span>Review the sort proposals: areas, threads, tasks, archive, merges, renames</span>
          </div>
          <h2>Slot marks</h2>
          <div className="kr">
            <span className="lg">
              <i className="dot" />
            </span>
            <span>Blocked on you (amber)</span>
          </div>
          <div className="kr">
            <span className="lg">
              <i className="spin" />
            </span>
            <span>Working</span>
          </div>
          <div className="kr">
            <span className="lg">
              <i className="dot hollow" />
            </span>
            <span>Your turn: the agent finished its reply</span>
          </div>
          <div className="kr">
            <span className="lg">
              <i className="idl" />
            </span>
            <span>Idle: no mark</span>
          </div>
          <p>Amber means it needs you, green means it succeeded, red means it failed.</p>
          <h2>Same as Claude Code</h2>
          {CC.map(([k, t]) => (
            <div className="kr" key={k}>
              <kbd>{k}</kbd>
              <span>{t}</span>
            </div>
          ))}
        </div>
      </div>
    </Modal>
  );
}
