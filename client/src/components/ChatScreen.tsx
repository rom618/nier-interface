import { useEffect } from "react";
import { setRail } from "../store/actions";
import { useCurrent } from "../store/selectors";
import { useStore } from "../store/store";
import { deriveActivity } from "../logic/activity";
import { AgentColumn, AgentView, MarginAgents, useAgentsOpen } from "./AgentColumn";
import { ChatHead } from "./ChatHead";
import { Composer } from "./Composer";
import { MarginLater } from "./LaterList";
import { Messages } from "./Messages";
import { useNow } from "./Primitives";
import { Rail } from "./Rail";

export function ChatScreen() {
  const cur = useCurrent();
  const events = useStore((s) => (s.current === null ? undefined : s.events[s.current]));
  const worker = useStore((s) => (s.current === null ? undefined : s.workers[s.current]));
  const since = useStore((s) => (s.current === null ? undefined : s.workingSince[s.current]));
  const rail = useStore((s) => s.rail);
  const agSel = useStore((s) => s.agSel);
  const loaded = useStore((s) => s.loaded);
  const loadError = useStore((s) => s.loadError);
  const othersCount = useStore((s) => s.items.filter((t) => t.topic_id !== cur?.topic.id).length);
  const agOpen = useAgentsOpen();
  const now = useNow(500);

  useEffect(() => {
    if (!othersCount && rail) setRail(false);
  }, [othersCount, rail]);

  return (
    <section className="view" id="v-chat" data-rail={rail ? "open" : "closed"} data-ag={agOpen ? "open" : "strip"}>
      <AgentColumn />
      <section className={`convo${agSel ? " viewing" : ""}`} aria-label="Conversation">
        <ChatHead />
        {agSel && <AgentView />}
        {cur && events ? (
          <Messages thread={cur.thread.id} events={events} activity={deriveActivity(cur.thread.id, events, worker, since)} now={now} />
        ) : (
          <div className="thread" id="thread">
            <div className="inner">
              <div className="sysline">{loadError ? `Cannot reach the backend: ${loadError}` : loaded ? "No topic selected" : "Loading"}</div>
            </div>
          </div>
        )}
        <Composer />
      </section>
      <Rail />
      <MarginAgents />
      <MarginLater />
      <div className="scrim" id="scrim" onClick={() => setRail(false)} />
    </section>
  );
}
