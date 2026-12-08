import { sortLater } from "../logic/outbox";
import { todoGroups } from "../logic/topics";
import { currentTopicId } from "../store/selectors";
import { set, useStore } from "../store/store";
import { ItemRow } from "./ItemRow";
import { MenuWrap, Chip, useNow } from "./Primitives";

export function useLater() {
  const items = useStore((s) => s.items);
  const cur = useStore(currentTopicId);
  return sortLater(items.filter((t) => !t.closed && !t.blocking && t.kind !== "route" && !t.laposte && t.topic_id === cur));
}

export function LaterChip() {
  const list = useLater();
  const now = useNow(30000);
  return (
    <MenuWrap
      hidden={!list.length}
      id="laterWrap"
      menuClass="laterpop"
      onOpen={() => set({ openItemId: null })}
      trigger={({ open, toggle }) => (
        <Chip id="laterChip" aria-haspopup="true" aria-expanded={open} onClick={toggle} hidden={!list.length}>
          for later <span id="laterN">{list.length}</span>
        </Chip>
      )}
    >
      {() => (
        <div id="laterList">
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
      {list.length > 0 && (
        <>
          <div className="mgh">For later</div>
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
        </>
      )}
    </div>
  );
}
