import { setModal, showSort } from "../store/actions";
import { Modal } from "./Primitives";

const NIER: [string, string][] = [
  ["Any key", "A character typed anywhere goes to the message box, Ctrl V too"],
  ["Alt 1 - 0", "Jump to slot 1-10 (0 is 10) from anywhere; an empty slot opens the switcher"],
  ["Alt Shift 1 - 0", "The same for slots 11-20"],
  ["Ctrl 1 - 0", "Move the open topic to slot 1-10 (swaps with the topic there) and pin it"],
  ["Ctrl Shift 1 - 0", "The same for slots 11-20"],
  ["Up Down", "In a question: move between choices"],
  ["Space, Enter", "In a question: select the choice (nothing is sent yet)"],
  ["Left Right, Tab", "In a question: previous or next question, then Review"],
  ["Ctrl Enter", "Send all answers"],
  ["Alt C, c", "Open Chat, the free conversation with no topic; again to go back. c without a message box"],
  ["Ctrl K, g", "Switch to any topic, pin it to a slot. In the composer Ctrl K kills to end of line, as in Claude Code. g without a message box"],
  ["t", "Without a message box: go through what waits in other topics, one conversation at a time; during it, t goes to the next one"],
  ["j k", "Move through the rail rows. Enter expands, a letter key picks a choice"],
  ["Alt, Ctrl", "Hold to show the slot numbers (Ctrl after half a second)"],
  ["Middle-click, x", "On a slot: close it. The topic stays and comes back to a slot when it needs you, or through Ctrl K"],
  ["Ctrl Z", "Reopen the slot you closed last (in the message box: once there is nothing left to undo)"],
  ["Alt P", "Model, effort and context menu. Also /model, /effort, /context"],
];

const CC: [string, string][] = [
  ["Enter", "Send. Shift+Enter adds a line"],
  ["Ctrl Z, Ctrl Shift Z", "In the box: undo and redo, pastes and cleared text included (Ctrl Y redoes too)"],
  ["Ctrl Enter", "Send now, into the running turn. In an empty box: send the queued messages now"],
  ["Esc", "Closes a menu or window, leaves an agent view, denies a permission or clears a question's pick, leaves shell mode (keeps your text, never interrupts), interrupts while working (your text stays), else leaves the composer"],
  ["Esc Esc", "Idle with text: clear the box. Idle and empty: rewind the conversation to before an earlier message"],
  ["Up", "In an empty box: take back the last queued message, then recall previous messages"],
  ["Shift Tab", "Cycle permission mode. The default is auto and nothing is shown for it; any other mode shows a small label by the composer"],
  ["/permissions", "Set it by command, for example /permissions plan"],
  ["/", "Commands at line start or after a space: model, compact, clear, agents and more. Tab takes the top match"],
  ["@", "Mention a file of the topic folder"],
  ["!", "At line start: shell mode"],
  ["Left", "With an empty composer: browse what runs in the background"],
  ["Ctrl O", "Detailed transcript"],
  ["Ctrl R", "Search the prompt history"],
  ["Ctrl F", "Find in this conversation: Enter next, Shift Enter previous, Esc closes"],
  ["Ctrl C", "In the box: clear the text (Up brings it back). Empty and working: interrupt. With a selection: copy"],
  ["Ctrl S", "Stash the text aside, it returns after the next send or on Ctrl S in an empty box"],
  ["Alt Up Down", "Outside the box: jump to your previous or next message"],
  ["?", "In an empty box: this help"],
  ["Ctrl ]", "pi only: then a character moves the caret to its next occurrence"],
  ["Alt T", "Show Tasks & background in the left column, also from the box. The background and files chips switch the column too"],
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
              <i className="dot new" />
            </span>
            <span>New reply (blue): the agent finished and waits for your next message; the slot name turns bold</span>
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
