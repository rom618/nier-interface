import { installExternalLinks } from "./logic/links";
import { isDesktop } from "./api/client";
import { useEffect } from "react";
import { ChatScreen } from "./components/ChatScreen";
import { Header } from "./components/Header";
import { Help } from "./components/Help";
import { SlotBar } from "./components/SlotBar";
import { MetaMenu } from "./components/MetaMenu";
import { MoveSheet } from "./components/MoveSheet";
import { SplitSheet } from "./components/SplitSheet";
import { Settings } from "./components/Settings";
import { ClosedModal } from "./components/ClosedList";
import { Lightbox } from "./components/Images";
import { Reader } from "./components/Reader";
import { PermPanel } from "./components/PermPanel";
import { SideAnswer } from "./components/SideAnswer";
import { LaposteSend } from "./components/LaposteCards";
import { HistorySearch, RenameThread, Rewind } from "./components/SmallModals";
import { Sort } from "./components/Sort";
import { Stats } from "./components/Stats";
import { Switcher } from "./components/Switcher";
import { TopicInfo } from "./components/TopicInfo";
import { Triage } from "./components/Triage";
import { UsageStrip } from "./components/UsageMeter";
import { useMobile } from "./components/Primitives";
import { installKeyboard } from "./keyboard";
import { diskLine, diskTitle } from "./logic/disk";
import { ConnectionLine } from "./components/ConnectionLine";
import { mirrorLine } from "./logic/readonly";
import { init, loadTheme, markCurrentRead, setRail, stopStream } from "./store/actions";
import { installNotifications } from "./store/notify";
import { installUpdates, relaunchNow } from "./store/update";
import { currentThread, useCurrentProvider } from "./store/selectors";
import { set, useStore } from "./store/store";

export function App() {
  const view = useStore((s) => s.view);
  const modal = useStore((s) => s.modal);
  const usage = useStore((s) => s.usage);
  const engine = useStore((s) => currentThread(s)?.thread.engine ?? null);
  const provider = useCurrentProvider();
  const toast = useStore((s) => s.toast);
  const live = useStore((s) => s.live);
  const boot = useStore((s) => s.boot);
  const alt = useStore((s) => s.alt);
  const mirror = useStore((s) => s.mirror);
  const updateBanner = useStore((s) => s.updateBanner);
  const disk = useStore((s) => s.disk);
  const asOf = useStore((s) => s.asOf);
  const hostLabel = useStore((s) => s.hostLabel);
  const mobile = useMobile();

  useEffect(() => {
    loadTheme();
    void init();
    const off = installKeyboard();
    const offLinks = isDesktop()
      ? installExternalLinks((url, background) =>
          background
            ? import("@tauri-apps/api/core").then((m) => m.invoke("open_url_background", { url }))
            : import("@tauri-apps/plugin-opener").then((m) => m.openUrl(url)),
        )
      : () => undefined;
    const offNotes = installNotifications();
    const offUpdates = installUpdates();
    window.addEventListener("focus", markCurrentRead);
    return () => {
      off();
      offLinks();
      offNotes();
      offUpdates();
      window.removeEventListener("focus", markCurrentRead);
      stopStream();
    };
  }, []);

  useEffect(() => {
    document.body.classList.toggle("alt", alt);
  }, [alt]);

  return (
    <div className="app">
      <UsageStrip usage={usage} engine={engine} provider={provider} />
      <Header />
      {!live && <ConnectionLine boot={boot} />}
      {updateBanner && (
        <div className="sysline" role="status" id="updateBanner">
          New version installed —{" "}
          <button onClick={() => void relaunchNow()}>
            Relaunch
          </button>
        </div>
      )}
      {disk && diskLine(disk) && (
        <div className={`sysline disk${disk.full ? " full" : ""}`} role="status" id="diskBanner" title={diskTitle(disk)}>
          {diskLine(disk)}
        </div>
      )}
      {mirror && (
        <div className="sysline" role="status" id="mirrorBanner">
          {mirrorLine(asOf, hostLabel)}
        </div>
      )}
      <main>
        {view === "chat" ? <ChatScreen /> : view === "stats" ? <Stats /> : view === "reader" ? <Reader /> : view === "settings" ? <Settings /> : <Sort />}
      </main>
      {mobile && <SlotBar />}
      {modal === "switcher" && <Switcher />}
      <Lightbox />
      {modal === "help" && <Help />}
      {modal === "triage" && <Triage />}
      {modal === "history" && <HistorySearch />}
      {modal === "rewind" && <Rewind />}
      {modal === "info" && <TopicInfo />}
      {modal === "meta" && <MetaMenu />}
      {modal === "move" && <MoveSheet />}
      {modal === "split" && <SplitSheet />}
      {modal === "perms" && <PermPanel />}
      {modal === "side" && <SideAnswer />}
      {modal === "laposte" && <LaposteSend />}
      {modal === "rename" && <RenameThread />}
      {modal === "closed" && <ClosedModal />}
      <div className={`toast${toast ? " show" : ""}`} id="toast" role="status">
        <span id="toastT">{toast?.text}</span>
        <button
          id="toastGo"
          onClick={() => {
            if (toast?.action) toast.action.run();
            else setRail(true);
            set({ toast: null });
          }}
        >
          {toast?.action?.label ?? "View"}
        </button>
      </div>
    </div>
  );
}
