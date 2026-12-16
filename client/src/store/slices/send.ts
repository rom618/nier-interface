import { type Held, type RewindOut } from "../../api/types";
import { type FormHeld, isForm, released } from "../../logic/formHold";
import { findThread } from "../../logic/threads";
import * as api from "../../api/client";
import { routeFor } from "../../logic/commands";
import { capsOf, commandAllowed } from "../../logic/engines";
import { appliesNote } from "../../logic/meta";
import { takeBackTarget, withHeld, withoutHeld } from "../../logic/queue";
import { replaceLocal } from "../../logic/events";
import { isPendingId } from "../../logic/pending";
import { currentCaps, currentThread } from "../selectors";
import { rt } from "../runtime";
import { getState, set } from "../store";
import { setSending } from "./items";
import { fail, loadThread, localEvent, patchDelivery, toast } from "./nav";
import { askSide, openAgents } from "./side";
import { PERM_MODES, applyMode, openPerms } from "./perms";

export interface SendSlice {
  held: Record<number, Held[]>;
  hold: Record<number, boolean>;
  typedAt: Record<number, number>;
  formHold: FormHeld;
}

export function sendInitial(): SendSlice {
  return {
    held: {},
    hold: {},
    typedAt: {},
    formHold: {},
  };
}

export function noteTyping(thread: number | null, text: string) {
  if (thread === null) return;
  set((s) => {
    const typedAt = { ...s.typedAt };
    if (text) typedAt[thread] = Date.now();
    else delete typedAt[thread];
    return { typedAt };
  });
}

export function releaseHeldForms() {
  const s = getState();
  const open = new Set(s.items.filter(isForm).map((i) => i.id));
  const ids = released(s.formHold, s.typedAt, Date.now());
  const gone = Object.keys(s.formHold).map(Number).filter((id) => !open.has(id));
  const drop = new Set([...ids, ...gone]);
  if (!drop.size) return;
  set((st) => ({ formHold: Object.fromEntries(Object.entries(st.formHold).filter(([id]) => !drop.has(Number(id)))) }));
}

export function hideForms(thread: number): number[] {
  const ids = getState()
    .items.filter((t) => !t.closed && t.blocking && t.thread_id === thread && (t.kind === "permission" || t.kind === "question"))
    .map((t) => t.id);
  if (ids.length) setSending(ids, true);
  return ids;
}

export function settleForms(ids: number[], overtaken: boolean) {
  if (ids.length && !overtaken) setSending(ids, false);
}

export function formsBack(ids: number[], e: unknown) {
  if (!ids.length) return;
  setSending(ids, false);
  toast(`Message not sent, the form is back: ${fail(e)}`);
}

function postLocal(thread: number, id: number) {
  const job = rt.inFlight.get(id);
  if (!job) return;
  let target = thread;
  const ready = isPendingId(thread) ? (rt.creations.get(thread) ?? Promise.reject(new Error("the thread was not created"))) : Promise.resolve(thread);
  ready
    .then((real) => {
      target = real;
      return api.sendMessage(real, { text: job.shell ? `!${job.text}` : job.text, ...(job.now ? { now: true } : {}) });
    })
    .then((out) => {
      rt.inFlight.delete(id);
      settleForms(job.hidden ?? [], (out.overtaken?.length ?? 0) > 0);
      const list = getState().events[target] ?? [];
      const mine = list.find((e) => e.id === id);
      if (out.held_id !== undefined) {
        const heldItem = { id: out.held_id, text: job.text, created: Date.now() };
        set((s) => ({
          events: { ...s.events, [target]: (s.events[target] ?? []).filter((e) => e.id !== id) },
          held: { ...s.held, [target]: withHeld(s.held[target] ?? [], heldItem) },
          hold: { ...s.hold, [target]: true },
        }));
        return;
      }
      const realId = out.event_id;
      if (realId !== undefined && mine && mine.kind === "user_text") {
        const body = { ...mine.body, delivery: mine.body.delivery === "delivered" ? "delivered" : "queued" } as typeof mine.body;
        set((s) => ({ events: { ...s.events, [target]: replaceLocal(list, id, { ...mine, id: realId, body }) } }));
      }
    })
    .catch((e) => {
      rt.inFlight.delete(id);
      formsBack(job.hidden ?? [], e);
      patchDelivery(target, id, "failed", fail(e));
    });
}

export function sendComposer(text: string, shell: boolean, now = false): boolean {
  const s = getState();
  const cur = currentThread(s);
  if (!cur) return false;
  const v = text.trim();
  if (!v) return false;
  const thread = cur.thread.id;
  if (v.startsWith("/") && !shell) {
    if (isPendingId(thread)) {
      toast("Still creating this thread");
      return true;
    }
    void runSlash(v, thread);
    return true;
  }
  const id = rt.localId;
  noteTyping(thread, "");
  rt.inFlight.set(id, { thread, text: v, shell, now, hidden: hideForms(thread) });
  localEvent(thread, "user_text", { text: v, shell, queued: s.workers[thread] === "working", delivery: "sending" }, "user");
  set((st) => ({ turn: { ...st.turn, [thread]: false } }));
  postLocal(thread, id);
  return true;
}

export function takeBackHeld(thread: number): string | null {
  const list = getState().held[thread] ?? [];
  const target = takeBackTarget(list, "", 0);
  if (!target) return null;
  set((s) => ({ held: { ...s.held, [thread]: withoutHeld(s.held[thread] ?? [], target.id) } }));
  api.takeBackHeld(thread, target.id).catch((e) => {
    if (e instanceof api.ApiError && e.status === 409) {
      toast("Already sent");
      return;
    }
    set((s) => ({ held: { ...s.held, [thread]: withHeld(s.held[thread] ?? [], target) } }));
    toast(`Could not take it back: ${fail(e)}`);
  });
  return target.text;
}

export function sendHeldNow(thread: number) {
  api.sendHeldNow(thread).catch((e) => toast(fail(e)));
}

export function retrySend(thread: number, eventId: number) {
  if (eventId < 0) {
    const list = getState().events[thread] ?? [];
    const ev = list.find((e) => e.id === eventId);
    if (!ev || ev.kind !== "user_text") return;
    rt.inFlight.set(eventId, { thread, text: ev.body.text, shell: !!ev.body.shell, now: false });
    patchDelivery(thread, eventId, "sending");
    postLocal(thread, eventId);
    return;
  }
  patchDelivery(thread, eventId, "queued");
  api.retryMessage(thread, eventId).catch((e) => patchDelivery(thread, eventId, "failed", fail(e)));
}

export function editFailed(thread: number, eventId: number) {
  const list = getState().events[thread] ?? [];
  const ev = list.find((e) => e.id === eventId);
  if (!ev || ev.kind !== "user_text") return;
  const text = ev.body.text;
  const shell = !!ev.body.shell;
  set((s) => ({ events: { ...s.events, [thread]: (s.events[thread] ?? []).filter((e) => e.id !== eventId) }, shell }));
  window.dispatchEvent(new CustomEvent("nier-fill-composer", { detail: text }));
  if (eventId > 0) api.withdrawMessage(thread, eventId).catch((e) => toast(`Could not withdraw: ${fail(e)}`));
}

async function runSlash(v: string, thread: number): Promise<boolean> {
  const [cmd, ...rest] = v.slice(1).split(/\s+/);
  const rawArg = rest.join(" ").trim();
  const arg = rawArg.toLowerCase();
  const route = routeFor(cmd, getState().commands[thread] ?? []);
  const f = findThread(getState().topics, thread);
  if (f && !commandAllowed(cmd, capsOf(getState().engines, f.thread.engine))) {
    localEvent(thread, "system", { text: `/${cmd} is not available with ${f.thread.engine}` }, "system");
    return true;
  }
  if (route === "server") return runServerCommand(thread, cmd, rawArg);
  if (cmd === "context") {
    set({ modal: "meta" });
    return true;
  }
  if (cmd === "model" || cmd === "effort") {
    if (!rawArg) {
      set({ modal: "meta" });
      return true;
    }
    await chooseModelEffort(cmd === "model" ? { model: arg === "default" ? null : arg } : { effort: arg === "default" ? null : arg });
    return true;
  }
  if (cmd === "resume") {
    const h = document.getElementById("history");
    h?.setAttribute("open", "");
    h?.scrollIntoView({ block: "center" });
    return true;
  }
  if (cmd === "tasks") {
    openAgents();
    return true;
  }
  if (cmd === "btw") {
    if (!rawArg) {
      toast("Usage: /btw <question>");
      return true;
    }
    void askSide(thread, rawArg);
    return true;
  }
  if (cmd === "agents") {
    openAgents();
    return true;
  }
  if (cmd === "help") {
    set({ modal: "help" });
    return true;
  }
  if (cmd === "rewind") {
    set({ modal: "rewind" });
    return true;
  }
  if (cmd === "permissions") {
    const mode = PERM_MODES.find((m) => arg && m.startsWith(arg)) ?? (arg === "edits" ? "accept edits" : undefined);
    if (!arg) {
      openPerms();
      return true;
    }
    if (mode) await applyMode(thread, mode);
    const cur = currentThread(getState());
    localEvent(
      thread,
      "system",
      {
        text: mode
          ? `Permission mode: ${mode}`
          : `Permission mode: ${cur?.topic.perm_mode ?? "auto"}. Use /permissions default, accept edits, plan or auto`,
      },
      "system",
    );
    return true;
  }
  return sendSkill(thread, v);
}

async function sendSkill(thread: number, v: string): Promise<boolean> {
  const hidden = hideForms(thread);
  try {
    const out = await api.sendMessage(thread, { text: v });
    settleForms(hidden, (out.overtaken?.length ?? 0) > 0);
  } catch (e) {
    formsBack(hidden, e);
    toast(`Command not sent: ${fail(e)}`);
    return false;
  }
  return true;
}

async function runServerCommand(thread: number, name: string, arg: string): Promise<boolean> {
  try {
    const out = await api.runCommand(thread, name, arg);
    if (out.note) localEvent(thread, "system", { text: out.note }, "system");
    return true;
  } catch (e) {
    toast(`/${name} failed: ${fail(e)}`);
    return false;
  }
}

export async function rewindTo(eventId: number, dryRun: boolean): Promise<RewindOut | null> {
  const cur = currentThread(getState());
  if (!cur) return null;
  try {
    const out = await api.rewindThread(cur.thread.id, eventId, dryRun);
    if (!dryRun) await loadThread(cur.thread.id, true);
    return out;
  } catch (e) {
    toast(`Rewind failed: ${fail(e)}`);
    return null;
  }
}

export async function chooseModelEffort(patch: { model?: string | null; effort?: string | null }) {
  const cur = currentThread(getState());
  if (!cur) return;
  const topic = cur.topic.id;
  const thread = cur.thread.id;
  try {
    const out = await api.setModelEffort(thread, patch);
    set((s) => ({
      topics: s.topics.map((t) => (t.id === topic ? { ...t, threads: t.threads.map((x) => (x.id === thread ? { ...x, model: out.model, effort: out.effort, model_effective: out.model ?? x.model_effective, effort_effective: out.effort ?? x.effort_effective } : x)) } : t)),
      metaApplies: { ...s.metaApplies, [thread]: appliesNote(out.applies) },
    }));
  } catch (e) {
    toast(`Not changed: ${fail(e)}`);
  }
}

export async function resumeFullContext(thread: number) {
  try {
    await api.resumeFull(thread);
    toast("Resuming with the full context");
  } catch (e) {
    toast(`Not resumed: ${fail(e)}`);
  }
}

export function runNierCommand(name: string) {
  const cur = currentThread(getState());
  if (cur) void runServerCommand(cur.thread.id, name, "");
}

export function toggleMeta() {
  set((s) => ({ modal: s.modal === "meta" ? null : "meta" }));
}

export function interrupt(): boolean {
  const s = getState();
  const cur = currentThread(s);
  if (!cur || !(s.activity[cur.thread.id]?.running || s.workers[cur.thread.id] === "working")) return false;
  void api.interruptThread(cur.thread.id).catch((e) => toast(`Interrupt failed: ${fail(e)}`));
  return true;
}

export function backgroundIt() {
  const cur = currentThread(getState());
  if (cur && currentCaps(getState()).has("background")) void api.backgroundThread(cur.thread.id).catch((e) => toast(fail(e)));
}
