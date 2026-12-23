import { useEffect } from "react";
import { setRail } from "../store/actions";
import { useCurrent } from "../store/selectors";
import { useStore } from "../store/store";
import { AgentColumn, AgentView, useAgentsOpen } from "./AgentColumn";
import { ChatEdges } from "./ChatEdges";
import { ChatHead } from "./ChatHead";
import { Composer } from "./composer/Composer";
import { FindBar } from "./FindBar";
import { MarginLater } from "./LaterList";
import { Messages } from "./Messages";
import { Rail } from "./Rail";
import { WalkBar } from "./WalkBar";

export function ChatScreen() {
  const cur = useCurrent();
  const events = useStore((s) => (s.current === null ? undefined : s.events[s.current]));
  const activity = useStore((s) => (s.current === null ? null : (s.activity[s.current] ?? null)));
  const rail = useStore((s) => s.rail);
  const agSel = useStore((s) => s.agSel);
  const loaded = useStore((s) => s.loaded);
  const loadError = useStore((s) => s.loadError);
  const othersCount = useStore((s) => s.items.filter((t) => t.topic_id !== cur?.topic.id).length);
  const agOpen = useAgentsOpen();

  useEffect(() => {
    if (!othersCount && rail) setRail(false);
  }, [othersCount, rail]);

  return (
    <section className="view" id="v-chat" data-rail={rail ? "open" : "closed"} data-ag={agOpen ? "open" : "closed"}>
      <AgentColumn />
      <section className={`convo${agSel ? " viewing" : ""}`} aria-label="Conversation">
        <ChatHead />
        <WalkBar />
        {agSel && <AgentView />}
        {cur && events ? (
          <Messages thread={cur.thread.id} events={events} activity={activity} />
        ) : (
          <div className="thread" id="thread">
            <div className="inner">
              <div className="sysline">{loadError ? `Cannot reach the backend: ${loadError}` : loaded ? "No topic selected" : "Loading"}</div>
            </div>
          </div>
        )}
        <FindBar />
        <Composer />
        <ChatEdges />
      </section>
      <Rail />
      <MarginLater />
      <div className="scrim" id="scrim" onClick={() => setRail(false)} />
    </section>
  );
}
