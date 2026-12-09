import { useState } from "react";
import type { Item } from "../api/types";
import { forPerson } from "../logic/closed";
import { sortLater } from "../logic/outbox";
import { todoGroups } from "../logic/topics";
import { currentTopicId } from "../store/selectors";
import { set, useStore } from "../store/store";
import { ClosedLink, ClosedList } from "./ClosedList";
import { ItemRow } from "./ItemRow";
import { MenuWrap, Chip, useNow } from "./Primitives";

export function useLater() {
  const items = useStore((s) => s.items);
  const cur = useStore(currentTopicId);
  return sortLater(items.filter((t) => !t.closed && !t.blocking && t.kind !== "route" && !t.laposte && t.topic_id === cur && forPerson(t)));
}

function LaterBody({ list, now, id }: { list: Item[]; now: number; id: string }) {
  const cur = useStore(currentTopicId);
  const [closed, setClosed] = useState(false);
  if (closed && cur !== null) return <ClosedList topic={cur} onBack={() => setClosed(false)} />;
  return (
    <>
      {list.length > 0 && (
        <ul className="rl">
          {todoGroups(list).map((g) => (
            <li key={g.label} className="tg2" data-group={g.label}>
              <div className="mgh">{g.label}</div>
              <ul className="rl">
                {g.items.map((t) => (
                  <ItemRow key={t.id} item={t} now={now} />
                ))}
              </ul>
            </li>
          ))}
        </ul>
      )}
      <ClosedLink id={id} onClick={() => setClosed(true)} />
    </>
  );
}

export function LaterChip() {
  const list = useLater();
  const now = useNow(30000);
  return (
    <MenuWrap
      id="laterWrap"
      menuClass="laterpop"
      onOpen={() => set({ openItemId: null })}
      trigger={({ open, toggle }) => (
        <Chip id="laterChip" aria-haspopup="true" aria-expanded={open} onClick={toggle}>
          later{" "}
          <span id="laterN" hidden={!list.length}>
            {list.length}
          </span>
        </Chip>
      )}
    >
      {() => (
        <div id="laterList">
          <LaterBody list={list} now={now} id="laterClosed" />
        </div>
      )}
    </MenuWrap>
  );
}

export function MarginLater() {
  const list = useLater();
  const now = useNow(30000);
  return (
    <div className="mgR" id="mgR">
      <LaterBody list={list} now={now} id="mgClosed" />
    </div>
  );
}
