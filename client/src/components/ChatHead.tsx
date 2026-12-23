import { flat } from "../logic/threads";
import { forPerson } from "../logic/closed";
import { changeEngine, changeTopicEngine, createThreadNamed, takeRetryName, openThread, openWaitOthers, openTopicInfo, setModal, setRail, showSide, startMove, startSplit, toggleArchive, togglePause, toggleDone, showTasks, toggleThreadArchive } from "../store/actions";
import { useState } from "react";
import type { Thread, Topic, WorkerState } from "../api/types";
import { autoNotice, engineBadge, initialEngine, isAuto, pickable } from "../logic/engines";
import { canAddThread, isChatTopic, needsArea } from "../logic/topics";
import { useCurrent, useCurrentAgents, useSideView } from "../store/selectors";
import { openTasks } from "../logic/tasks";
import { openDocPage } from "../store/reader";
import { set, useStore } from "../store/store";
import { IconAgent, IconBook, IconCheck, IconChevDown, IconFiles, IconLeft, IconMore, IconTodo } from "./Icon";
import { LaterChip } from "./LaterList";
import { EnginePick } from "./EnginePick";
import { Chip, IconBtn, Ind, MenuWrap, useMobile } from "./Primitives";
import { useAgentsOpen } from "./AgentColumn";

export function ChatHead() {
  const cur = useCurrent();
  const agSel = useStore((s) => s.agSel);
  const items = useStore((s) => s.items);
  const workers = useStore((s) => s.workers);
  const rail = useStore((s) => s.rail);
  const agents = useCurrentAgents();
  const agOpen = useAgentsOpen();
  const picks = useStore((s) => s.picks);
  const sideTab = useSideView();
  const mobile = useMobile();
  const tasks = useStore((s) => (s.current === null ? undefined : s.tasks[s.current]));
  if (!cur) return <div className="chead" />;
  const { thread, topic } = cur;
  const ag = agSel ? agents.find((a) => a.id === agSel) : null;
  const others = items.filter((t) => t.topic_id !== topic.id && !t.closed && forPerson(t));
  const bn = others.filter((t) => t.blocking && !picks[t.id]).length;
  const ln = others.length - others.filter((t) => t.blocking).length;
  const chat = isChatTopic(topic);
  const done = thread.base === "done";
  const paused = thread.base === "paused";
  const running = agents.filter((a) => a.state === "running").length;

  return (
    <div className="chead">
      <IconBtn id="agBack" aria-label="Back to conversation" hidden={!ag} onClick={() => set({ agSel: null })}>
        <IconLeft />
      </IconBtn>
      <Chip
        id="agChip"
        pressed={agOpen && sideTab === "agents"}
        hidden={!mobile || (!agents.length && !agOpen)}
        onClick={() => showSide("agents")}
      >
        {running ? <i className="spin" /> : <IconAgent />}
        <span className="cl">background</span>
        <span>{agents.filter((a) => a.state === "running").length}</span>
      </Chip>
      {mobile && tasks && tasks.length > 0 && (
        <Chip id="tasksChip" className="cnt" pressed={agOpen && sideTab === "agents"} title="Tasks of this thread (Alt T)" aria-label={`${openTasks(tasks).length} open tasks`} onClick={showTasks}>
          <IconCheck />
          <span className="cl">tasks</span>
          <span id="tasksN">{openTasks(tasks).length}</span>
        </Chip>
      )}
      <div className="crumb" id="crumb">
        {ag ? (
          <>
            <span className="area">{topic.name}</span>
            <span className="area">{thread.title}</span>
            <h1>{ag.desc}</h1>
          </>
        ) : (
          <>
            <span className="area">{topic.name}</span>
            {topic.threads.length > 1 || canAddThread(topic) ? (
              <ThreadPicker topic={topic} thread={thread} workers={workers} />
            ) : (
              <>
                <h1>{thread.title}</h1>
              </>
            )}
            <EngineTag thread={thread} />
            {paused && (
              <span className="ps" id="cPaused">
                paused
              </span>
            )}
            {thread.archived && (
              <span className="ps" id="cArchived">
                archived
              </span>
            )}
          </>
        )}
      </div>
      {!chat && topic.doc_page && (
        <Chip id="docChip" className="docchip" title={topic.doc_page} onClick={() => void openDocPage(topic.doc_page)}>
          <IconBook />
          <span className="cl">docs</span>
        </Chip>
      )}
      <Chip id="filesChip" hidden={!mobile} pressed={agOpen && sideTab === "files"} onClick={() => showSide("files")}>
        <IconFiles />
        <span className="cl">files</span>
      </Chip>
      <LaterChip />
      <Chip id="todoBtn" aria-label="Other topics" pressed={rail} hidden={!others.length} className="cnt" onClick={() => setRail(!rail)}>
        <IconTodo />
        <span className="cl">other topics</span>
        <span
          className="amb"
          id="todoB"
          role={bn ? "button" : undefined}
          aria-label={bn ? `Open the oldest of ${bn} waiting on you` : undefined}
          title={bn ? "Open the conversation that waits on you, oldest first; click again for the next" : undefined}
          onClick={(e) => {
            if (!bn) return;
            e.stopPropagation();
            openWaitOthers();
          }}
        >
          {bn || ""}
        </span>
        <span id="todoL">{ln ? `${bn ? "\u00b7 " : ""}${ln}` : ""}</span>
      </Chip>
      {!chat && (
        <button className="quiet" id="done" onClick={() => void toggleDone()}>
          {done ? "Reopen" : "Done"}
        </button>
      )}
      <MoreMenu topic={topic} thread={thread} chat={chat} />
    </div>
  );
}

function MoreMenu({ topic, thread, chat }: { topic: Topic; thread: Thread; chat: boolean }) {
  const engines = useStore((s) => s.engines);
  const laposte = useStore((s) => s.laposte);
  const archived = topic.state === "archived";
  const paused = thread.base === "paused";
  return (
    <MenuWrap
      trigger={({ open, toggle }) => (
        <IconBtn id="more" aria-label="More" aria-haspopup="true" aria-expanded={open} onClick={toggle}>
          <IconMore />
        </IconBtn>
      )}
    >
      {(close) => (
        <>
          {!chat && (
            <>
              <button
                id="topicInfo"
                role="menuitem"
                onClick={() => {
                  close();
                  openTopicInfo();
                }}
              >
                Topic info
              </button>
              <button
                id="renameThread"
                role="menuitem"
                onClick={() => {
                  close();
                  setModal("rename");
                }}
              >
                Rename thread
              </button>
              <button
                id="archiveThread"
                role="menuitem"
                onClick={() => {
                  close();
                  void toggleThreadArchive();
                }}
              >
                {thread.archived ? "Unarchive thread" : "Archive thread"}
              </button>
              <button
                id="moveThread"
                role="menuitem"
                onClick={() => {
                  close();
                  startMove();
                }}
              >
                Move to topic
              </button>
              {laposte && laposte.state !== "off" && (
                <button
                  id="laposteSend"
                  role="menuitem"
                  onClick={() => {
                    close();
                    setModal("laposte");
                  }}
                >
                  Send La Poste message
                </button>
              )}
              <button
                id="splitTopic"
                role="menuitem"
                onClick={() => {
                  close();
                  startSplit(topic.id);
                }}
              >
                Split topic...
              </button>
              <button
                id="pause"
                role="menuitem"
                onClick={() => {
                  close();
                  void togglePause();
                }}
              >
                {paused ? "Resume" : "Pause"}
              </button>
              <button
                id="archive"
                role="menuitem"
                onClick={() => {
                  close();
                  void toggleArchive();
                }}
              >
                {archived ? "Unarchive" : "Archive"}
              </button>
            </>
          )}
          {!thread.pending && <span className="mh">Engine</span>}
          {!thread.pending && Object.values(engines).map((e) => (
            <button
              key={e.name}
              role="menuitemradio"
              aria-checked={thread.engine === e.name}
              data-engine={e.name}
              title={`Switching writes a summary, stops this agent and resumes on ${e.label}${isAuto(engines, e.name) ? `. ${autoNotice(e.label)}` : ""}`}
              onClick={() => void changeEngine(topic.id, thread.id, e.name)}
            >
              <span className="mr">
                {e.label}
                {isAuto(engines, e.name) && <span className="tag">Auto</span>}
              </span>
              <IconCheck className="ck" />
            </button>
          ))}
          {!chat && !topic.pending && (
            <>
              <span className="mh">New threads in this topic</span>
              {Object.values(engines).map((e) => (
                <button
                  key={e.name}
                  role="menuitemradio"
                  aria-checked={topic.default_engine === e.name}
                  data-topic-engine={e.name}
                  title={`New threads of this topic start on ${e.label}; existing threads keep theirs`}
                  onClick={() => void changeTopicEngine(topic.id, e.name)}
                >
                  <span className="mr">
                    {e.label}
                    {isAuto(engines, e.name) && <span className="tag">Auto</span>}
                  </span>
                  <IconCheck className="ck" />
                </button>
              ))}
            </>
          )}
        </>
      )}
    </MenuWrap>
  );
}

function EngineTag({ thread }: { thread: Thread }) {
  const engines = useStore((s) => s.engines);
  const badge = engineBadge(engines, thread);
  if (!badge) return null;
  return (
    <span className="tag eng" data-engine={thread.engine} title={badge.title}>
      {badge.label}
    </span>
  );
}

function NewThread({ close, topic }: { close: () => void; topic: Topic }) {
  const engines = useStore((s) => s.engines);
  const [title, setTitle] = useState(() => takeRetryName("thread"));
  const [naming, setNaming] = useState(() => title !== "");
  const [confirming, setConfirming] = useState(false);
  const [engine, setEngine] = useState<string | null>(null);
  const preselect = () => initialEngine(pickable(engines), topic.default_engine);
  const create = (name: string, chosen: string) => {
    createThreadNamed(name, chosen);
    close();
  };
  if (engine !== null)
    return (
      <div className="newname" id="newThreadStep">
        <small>{`\u201c${title.trim()}\u201d: which engine?`}</small>
        <EnginePick value={engine} onChange={setEngine} onSubmit={() => create(title, engine)} autoFocus />
        <button id="newThreadCreate" className="btn primary sm" onClick={() => create(title, engine)}>
          Create
        </button>
      </div>
    );
  if (confirming)
    return (
      <div className="newname" id="newThreadArea">
        <small>{`This makes ${topic.name} an area that holds several threads`}</small>
        <button id="newThreadAreaOk" className="btn primary sm" autoFocus onClick={() => { setConfirming(false); setNaming(true); }}>
          Confirm
        </button>
        <button id="newThreadAreaNo" className="btn sm" onClick={() => setConfirming(false)}>
          Cancel
        </button>
      </div>
    );
  if (!naming)
    return (
      <button id="newThread" onClick={() => (needsArea(topic) ? setConfirming(true) : setNaming(true))}>
        <span className="mi">New thread</span>
      </button>
    );
  return (
    <div className="newname">
      <input
        id="newThreadName"
        autoFocus
        value={title}
        placeholder="Name the new thread"
        aria-label="New thread name"
        maxLength={100}
        onChange={(e) => setTitle(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            setNaming(false);
            setTitle("");
          }
          if (e.key === "Enter" && title.trim()) setEngine(preselect());
        }}
      />
    </div>
  );
}

function ThreadPicker({ topic, thread, workers }: { topic: Topic; thread: Thread; workers: Record<number, WorkerState> }) {
  const [showArchived, setShowArchived] = useState(false);
  const list = flat(topic);
  const archived = flat(topic, true);
  const row = (close: () => void) => (x: { thread: Thread; depth: number }) => (
    <button
      key={x.thread.id}
      data-thread={x.thread.id}
      className={`${x.thread.id === thread.id ? "cur" : ""}${x.thread.pending ? " pending" : ""}`}
      title={x.thread.pending ? "Creating" : undefined}
      style={{ paddingLeft: 12 + x.depth * 20 }}
      onClick={() => {
        close();
        void openThread(x.thread.id);
      }}
    >
      <span className="mr">
        <Ind mark={x.thread.state === "needs-you" ? "needs" : workers[x.thread.id] === "working" ? "working" : x.thread.state === "your-turn" ? "turn" : "none"} bg={workers[x.thread.id] === "working" ? 0 : (x.thread.bg ?? 0)} />
        <span className="mi">
          {x.thread.title}
          {workers[x.thread.id] === "working" ? <small>working</small> : (x.thread.bg ?? 0) > 0 && <small>in background</small>}
        </span>
        <EngineTag thread={x.thread} />
      </span>
      <IconCheck className="ck" />
    </button>
  );
  return (
    <MenuWrap
      menuClass="left tlist noscrollbar"
      onOpen={() => setShowArchived(thread.archived)}
      trigger={({ open, toggle }) => (
        <button className="tpick" aria-haspopup="true" aria-expanded={open} onClick={toggle}>
          {thread.title}
          <IconChevDown />
        </button>
      )}
    >
      {(close) => (
        <>
          {canAddThread(topic) && <NewThread close={close} topic={topic} />}
          {list.map(row(close))}
          {archived.length > 0 && (
            <button id="archivedThreads" className="tarch" aria-expanded={showArchived} onClick={() => setShowArchived(!showArchived)}>
              <span className="mi">Archived threads ({archived.length})</span>
            </button>
          )}
          {showArchived && archived.map(row(close))}
        </>
      )}
    </MenuWrap>
  );
}
