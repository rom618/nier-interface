import { isDesktop } from "../api/client";
import { withoutHeld } from "../logic/formHold";
import { dueNotes, emptyMemo } from "../logic/notify";
import { openTopic } from "./actions";
import { currentTopicId } from "./selectors";
import { getState } from "./store";

const plugin = () => import("@tauri-apps/plugin-notification");

async function jump(topic: number) {
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  const w = getCurrentWindow();
  await w.unminimize();
  await w.show();
  await w.setFocus();
  openTopic(topic);
}

export function installNotifications(): () => void {
  if (!isDesktop()) return () => undefined;
  const memo = emptyMemo();
  let primed = false;
  let stopped = false;
  let unlisten: (() => void) | undefined;
  void plugin()
    .then((m) => m.onAction((a) => {
      const topic = Number(a.notification?.extra.topic);
      if (topic) void jump(topic);
    }))
    .then((l) => {
      if (stopped) void l.unregister();
      else unlisten = () => void l.unregister();
    });
  const tick = () => {
    const s = getState();
    if (!s.loaded) return;
    const focused = document.hasFocus() && document.visibilityState === "visible" && s.view === "chat" ? currentTopicId(s) : null;
    const notes = dueNotes(s.topics, withoutHeld(s.items, s.formHold), s.events, Date.now(), s.prefs.notifyAfter, focused, memo);
    if (!primed) {
      primed = true;
      return;
    }
    if (!s.prefs.notify || s.readOnly || !notes.length) return;
    void plugin().then((m) => notes.forEach((n) => m.sendNotification({ title: n.title, body: n.body, extra: { topic: n.topic } })));
  };
  const timer = setInterval(tick, 5000);
  tick();
  return () => {
    stopped = true;
    clearInterval(timer);
    unlisten?.();
  };
}
