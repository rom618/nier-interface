import { accountMark } from "../logic/accounts";
import { setModal, setTheme, showStats } from "../store/actions";
import { toggleReader } from "../store/reader";
import { useStore } from "../store/store";
import { IconCheck, IconGear, IconStats } from "./Icon";
import { IconBtn, MenuWrap, useMobile, useNow } from "./Primitives";
import { SlotBar } from "./SlotBar";
import { UsageMeter } from "./UsageMeter";

export function Header() {
  const view = useStore((s) => s.view);
  const usage = useStore((s) => s.usage);
  const current = useStore((s) => (s.current === null ? null : (s.threadAccounts[s.current] ?? null)));
  const route = useStore((s) => (s.current === null ? undefined : s.threadRoutes[s.current]));
  const meta = useStore((s) => (s.current === null ? undefined : s.meta[s.current]));
  const worker = useStore((s) => (s.current === null ? undefined : s.workers[s.current]));
  const now = useNow(30000);
  const mark = accountMark(current, route, meta, worker, now);
  const theme = useStore((s) => s.theme);
  const mobile = useMobile();
  return (
    <header className="top" id="top">
      <button type="button" className="brand" id="brand" aria-label="Nier reader" aria-pressed={view === "reader"} onClick={toggleReader}>
        Nier
      </button>
      {!mobile && <SlotBar />}
      <UsageMeter usage={usage} active={current} mark={mark} />
      <IconBtn id="statsBtn" aria-label="Stats" aria-pressed={view === "stats"} onClick={() => showStats(view !== "stats")}>
        <IconStats />
      </IconBtn>
      <MenuWrap
        trigger={({ open, toggle }) => (
          <IconBtn id="gear" aria-label="Settings" aria-haspopup="true" aria-expanded={open} onClick={toggle}>
            <IconGear />
          </IconBtn>
        )}
      >
        {(close) => (
          <>
            <button
              role="menuitem"
              id="helpBtn"
              onClick={() => {
                close();
                setModal("help");
              }}
            >
              Shortcuts
            </button>
            <span className="mh">Theme</span>
            {(["light", "auto", "dark"] as const).map((t) => (
              <button key={t} role="menuitemradio" aria-pressed={theme === t} data-theme-set={t} onClick={() => setTheme(t)}>
                {t[0].toUpperCase() + t.slice(1)}
                <IconCheck className="ck" />
              </button>
            ))}
          </>
        )}
      </MenuWrap>
    </header>
  );
}
