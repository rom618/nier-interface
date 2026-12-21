import { useRef } from "react";
import { ageStr, minutesSince } from "../logic/format";
import { markLabel, markOf, topicState, topicSubtitle, waitingSince } from "../logic/threads";
import { firstFree } from "../logic/slots";
import { closeSlot, openSlot, setModal, setRail, swapSlots, toggleChat } from "../store/actions";
import { CHAT_NOT_READY, chatMissing, isChatTopic } from "../logic/topics";
import { useStore } from "../store/store";
import { IconChat, IconSearch } from "./Icon";
import { Ind, useNow } from "./Primitives";

export function SlotBar() {
  const slots = useStore((s) => s.slots);
  const topics = useStore((s) => s.topics);
  const items = useStore((s) => s.items);
  const current = useStore((s) => s.current);
  const view = useStore((s) => s.view);
  const picks = useStore((s) => s.picks);
  const readOnly = useStore((s) => s.readOnly);
  const loaded = useStore((s) => s.loaded);
  const events = useStore((s) => s.events);
  const lastThread = useStore((s) => s.lastThread);
  const now = useNow(30000);
  const drag = useRef<number | null>(null);
  const curTopic = topics.find((t) => t.threads.some((x) => x.id === current))?.id ?? null;

  const unslotted = topics.filter((t) => t.state === "active" && !isChatTopic(t) && !slots.includes(t.id)).length;
  const onChat = view === "chat" && topics.some((t) => isChatTopic(t) && t.threads.some((x) => x.id === current));
  const noChat = chatMissing(topics, loaded);
  const full = firstFree(slots) < 0;
  const oneRow = slots.slice(10).every((x) => x === null);
  const chatNeeds = topics.some((t) => isChatTopic(t) && topicState(t, items).needs);
  const nb = items.filter((t) => !t.closed && t.blocking && t.topic_id !== curTopic && !picks[t.id]).length;

  return (
    <div className="slotwrap" id="slotwrap">
      <button
        className="icon sbtn chatbtn"
        id="chatBtn"
        aria-label={noChat ? CHAT_NOT_READY : "Chat (Alt C)"}
        title={noChat ? CHAT_NOT_READY : "Chat (Alt C)"}
        aria-pressed={onChat}
        disabled={noChat}
        onClick={() => void toggleChat()}
      >
        <IconChat />
        {chatNeeds && <i className="dot" />}
      </button>
      <nav className={`slotbar${oneRow ? " one" : ""}`} id="slotbar" aria-label="Topic slots">
        {slots.map((tid, i) => {
          const t = tid === null ? null : topics.find((x) => x.id === tid);
          if (!t) {
            return (
              <button
                key={i}
                className="slot empty"
                data-i={i}
                tabIndex={-1}
                aria-label={`Slot ${i + 1}, empty: choose a topic`}
                title="Choose a topic for this slot"
                onClick={() => openSlot(i)}
                onDragOver={(e) => {
                  if (drag.current !== null) e.preventDefault();
                }}
                onDrop={(e) => {
                  e.preventDefault();
                  if (!readOnly && drag.current !== null && drag.current !== i) swapSlots(drag.current, i);
                  drag.current = null;
                }}
              >
                <span className="sn">{i + 1}</span>
              </button>
            );
          }
          const ts = topicState(t, items);
          const mark = markOf(ts);
          const on = view === "chat" && t.id === curTopic;
          const since = waitingSince(t, items, events);
          const age = since === null ? null : ageStr(minutesSince(since, now));
          const label = markLabel(mark, ts.background) + (mark === "none" && ts.background > 0 ? ` (${ts.background} running)` : "");
          const state = age ? `${label} for ${age}` : label;
          const sub = topicSubtitle(t, lastThread[t.id]);
          return (
            <button
              key={i}
              className={`slot${on ? " active" : ""}${mark === "turn" || mark === "needs" ? " unread" : ""}`}
              title={sub ? `${t.name}: ${state}\n${sub}` : `${t.name}: ${state}`}
              data-i={i}
              data-topic={t.name}
              draggable={!readOnly}
              aria-label={`Slot ${i + 1}, ${t.name}, ${state}`}
              onClick={() => openSlot(i)}
              onAuxClick={(e) => {
                if (e.button !== 1 || readOnly) return;
                e.preventDefault();
                void closeSlot(i);
              }}
              onDragStart={(e) => {
                drag.current = i;
                try {
                  e.dataTransfer.setData("text/plain", String(i));
                } catch {
                  drag.current = i;
                }
              }}
              onDragOver={(e) => {
                if (drag.current !== null) e.preventDefault();
              }}
              onDrop={(e) => {
                e.preventDefault();
                if (!readOnly && drag.current !== null && drag.current !== i) swapSlots(drag.current, i);
                drag.current = null;
              }}
            >
              <span className="sn">{i + 1}</span>
              <span className="st">
                <span className="sl">{t.name}</span>
                {sub && <span className="sl2">{sub}</span>}
              </span>
              {age && <span className="sa">{age}</span>}
              <Ind mark={mark} bg={ts.background} />
              <span
                className="sx"
                role="button"
                aria-label={`Close slot ${i + 1}, ${t.name}`}
                title="Close this slot (middle-click works too). The topic stays; it comes back when it needs you, or with Ctrl K"
                onClick={(e) => {
                  e.stopPropagation();
                  void closeSlot(i);
                }}
              >
                {"\u00d7"}
              </span>
            </button>
          );
        })}
      </nav>
      <div className="slotx" id="slotx">
        <button className="icon sbtn" id="swBtn" aria-label="Switch topic (Ctrl K)" title="Ctrl K" onClick={() => setModal("switcher")}>
          <IconSearch />
        </button>
        {full && unslotted > 0 && (
          <button className="slot more" id="overChip" onClick={() => setModal("switcher")}>
            +{unslotted} more
          </button>
        )}
        {nb > 0 && (
          <button className="slot more phoneonly" id="needChip" onClick={() => setRail(true)}>
            <i className="dot" />
            {nb}
          </button>
        )}
      </div>
    </div>
  );
}
