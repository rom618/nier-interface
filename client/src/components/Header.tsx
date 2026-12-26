import { accountMark } from "../logic/accounts";
import { showRoadmap, showSettings, showStats } from "../store/actions";
import { toggleReader } from "../store/reader";
import { currentThread, useCurrentProvider } from "../store/selectors";
import { useStore } from "../store/store";
import { IconGear, IconRoad, IconStats } from "./Icon";
import { IconBtn, useMobile, useNow } from "./Primitives";
import { SlotBar } from "./SlotBar";
import { UsageMeter } from "./UsageMeter";

export function Header() {
  const view = useStore((s) => s.view);
  const usage = useStore((s) => s.usage);
  const engine = useStore((s) => currentThread(s)?.thread.engine ?? null);
  const provider = useCurrentProvider();
  const current = useStore((s) => (s.current === null ? null : (s.threadAccounts[s.current] ?? null)));
  const route = useStore((s) => (s.current === null ? undefined : s.threadRoutes[s.current]));
  const meta = useStore((s) => (s.current === null ? undefined : s.meta[s.current]));
  const worker = useStore((s) => (s.current === null ? undefined : s.workers[s.current]));
  const now = useNow(30000);
  const mark = accountMark(current, route, meta, worker, now);
  const mobile = useMobile();
  return (
    <header className="top" id="top">
      <button type="button" className="brand" id="brand" aria-label="Nier reader" aria-pressed={view === "reader"} onClick={toggleReader}>
        Nier
      </button>
      {!mobile && <SlotBar />}
      <UsageMeter usage={usage} engine={engine} provider={provider} active={current} mark={mark} />
      <IconBtn id="roadmapBtn" aria-label="Road map" title="Road map" aria-pressed={view === "roadmap"} onClick={() => showRoadmap(view !== "roadmap")}>
        <IconRoad />
      </IconBtn>
      <IconBtn id="statsBtn" aria-label="Stats" aria-pressed={view === "stats"} onClick={() => showStats(view !== "stats")}>
        <IconStats />
      </IconBtn>
      <IconBtn id="gear" aria-label="Settings" aria-pressed={view === "settings"} onClick={() => showSettings(view !== "settings")}>
        <IconGear />
      </IconBtn>
    </header>
  );
}
