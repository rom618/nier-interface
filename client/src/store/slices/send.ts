import { type Held, type RewindOut } from "../../api/types";
import { type FormHeld, isForm, released } from "../../logic/formHold";
import { findThread } from "../../logic/threads";
import * as api from "../../api/client";
import { routeFor } from "../../logic/commands";
import { capsOf, commandAllowed } from "../../logic/engines";
import { appliesNote } from "../../logic/meta";
import { takeBackTarget, withHeld, withoutHeld } from "../../logic/queue";
import { UNSENT_RETRYING, replaceLocal } from "../../logic/events";
import { drafts, returnedDraft } from "../../logic/drafts";
import { LEASE_MS, WINDOW, retryDelay, unsent } from "../../logic/unsent";
import { isPendingId } from "../../logic/pending";
import { currentCaps, currentThread } from "../selectors";
import { rt } from "../runtime";
import { getState, set } from "../store";
import { setSending } from "./items";
import { applyEvent, fail, loadThread, localEvent, patchDelivery, toast } from "./nav";
import { askSide, openAgents } from "./side";
import { PERM_MODES, applyMode, openPerms } from "./perms";
import { showRoadmap } from "./roadmap";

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

const RETRIED_STATUS = [502, 503, 504, 507];
const isTransient = (e: unknown) => !(e instanceof api.ApiError) || RETRIED_STATUS.includes(e.status);

function saved(ok: boolean) {
  if (!ok) toast("Could not save the unsent message in this browser; it will not survive a reload");
}

function scheduleRetry(id: number) {
  const job = rt.inFlight.get(id);
  if (!job) return;
  const prev = rt.retries.get(id);
  const attempt = prev ? prev.attempt + 1 : 0;
  if (prev?.timer) clearTimeout(prev.timer);
  rt.retries.set(id, { attempt, timer: setTimeout(() => retrySend(job.thread, id), retryDelay(attempt)) });
}

function giveBack(thread: number, id: number, text: string, shell: boolean, forms: number[], e: unknown) {
  set((s) => ({ events: { ...s.events, [thread]: (s.events[thread] ?? []).filter((x) => x.id !== id) }, shell }));
  if (currentThread(getState())?.thread.id === thread) window.dispatchEvent(new CustomEvent("nier-fill-composer", { detail: returnedDraft(drafts.get(thread), text) }));
  else drafts.set(thread, returnedDraft(drafts.get(thread), text));
  if (forms.length) setSending(forms, false);
  toast(`Message not sent, it is back in the box${forms.length ? ", the form is back" : ""}: ${fail(e)}`);
}

function postLocal(thread: number, id: number) {
  const job = rt.inFlight.get(id);
  if (!job) return;
  let target = thread;
  let posted = false;
  const ready = isPendingId(thread) ? (rt.creations.get(thread) ?? Promise.reject(new Error("the thread was not created"))) : Promise.resolve(thread);
  ready
    .then((real) => {
      target = real;
      posted = true;
      saved(unsent.add(real, { clientId: job.clientId, text: job.text, shell: job.shell, now: job.now, created: Date.now(), owner: WINDOW, lease: Date.now() + LEASE_MS }));
      return api.sendMessage(real, { text: job.shell ? `!${job.text}` : job.text, ...(job.now ? { now: true } : {}), client_id: job.clientId });
    })
    .then((out) => {
      rt.inFlight.delete(id);
      rt.shown.delete(job.clientId);
      rt.retries.delete(id);
      saved(unsent.remove(target, job.clientId));
      if (job.remember) drafts.pushCleared(thread, job.text);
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
      if (posted && isTransient(e)) {
        patchDelivery(target, id, "failed", e instanceof api.ApiError ? `${UNSENT_RETRYING} (${e.message})` : UNSENT_RETRYING);
        scheduleRetry(id);
        return;
      }
      rt.inFlight.delete(id);
      rt.shown.delete(job.clientId);
      rt.retries.delete(id);
      saved(unsent.remove(target, job.clientId));
      giveBack(target, id, job.text, job.shell, job.hidden ?? [], e);
    });
}

export function retryUnsentNow() {
  for (const [id, r] of [...rt.retries]) if (r.timer) retrySend(rt.inFlight.get(id)?.thread ?? 0, id);
}

export function resumeUnsent() {
  const live = new Set([...rt.inFlight.values()].map((j) => j.clientId));
  const now = Date.now();
  for (const thread of unsent.threads()) {
    const mine = new Set(unsent.claimable(thread, now).map((u) => u.clientId));
    for (const u of unsent.list(thread)) {
      if (live.has(u.clientId)) continue;
      const claim = mine.has(u.clientId);
      const shown = rt.shown.get(u.clientId);
      if (shown !== undefined && !claim) continue;
      const id = shown ?? rt.localId--;
      rt.shown.set(u.clientId, id);
      if (claim) rt.inFlight.set(id, { thread, text: u.text, shell: u.shell, now: u.now, clientId: u.clientId, remember: true });
      void loadThread(thread).then(() => {
        if (rt.shown.get(u.clientId) !== id) return;
        const list = getState().events[thread] ?? [];
        if (!list.some((e) => e.id === id)) {
          const seq = (list.length ? list[list.length - 1].seq : 0) + 1;
          applyEvent({ id, thread_id: thread, seq, ts: Date.now(), kind: "user_text", role: "user", body: { text: u.text, shell: u.shell, queued: false, delivery: "sending" } });
        }
        if (claim && rt.inFlight.has(id)) postLocal(thread, id);
      });
    }
  }
}

export function dropGoneBubbles() {
  const kept = new Set(unsent.threads().flatMap((t) => unsent.list(t).map((u) => u.clientId)));
  const owned = new Set([...rt.inFlight.values()].map((j) => j.clientId));
  const gone = [...rt.shown].filter(([cid]) => !kept.has(cid) && !owned.has(cid));
  if (!gone.length) return;
  const ids = new Set(gone.map(([, id]) => id));
  for (const [cid] of gone) rt.shown.delete(cid);
  set((s) => ({ events: Object.fromEntries(Object.entries(s.events).map(([t, list]) => [t, list.filter((e) => !ids.has(e.id))])) }));
}

if (typeof window !== "undefined") window.addEventListener("storage", dropGoneBubbles);

rt.onLive = () => {
  retryUnsentNow();
  resumeUnsent();
  rt.resumeTimer ??= setInterval(resumeUnsent, LEASE_MS / 2);
};

export function sendComposer(text: string, shell: boolean, now = false, remember = false): boolean {
  const s = getState();
  const cur = currentThread(s);
  if (!cur) return false;
  const v = text.trim();
  if (!v) return false;
  const thread = cur.thread.id;
  if (v.startsWith("/") && !shell) {
    if (remember) drafts.pushCleared(thread, v);
    if (isPendingId(thread)) {
      toast("Still creating this thread");
      return true;
    }
    void runSlash(v, thread);
    return true;
  }
  const id = rt.localId;
  noteTyping(thread, "");
  rt.inFlight.set(id, { thread, text: v, shell, now, clientId: crypto.randomUUID(), remember, hidden: hideForms(thread) });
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
    const job = rt.inFlight.get(eventId);
    if (!ev || ev.kind !== "user_text" || !job) return;
    const retry = rt.retries.get(eventId);
    if (retry?.timer) clearTimeout(retry.timer);
    if (retry) rt.retries.set(eventId, { attempt: retry.attempt, timer: null });
    patchDelivery(thread, eventId, "sending");
    postLocal(thread, eventId);
    return;
  }
  patchDelivery(thread, eventId, "queued");
  api.retryMessage(thread, eventId).catch((e) => patchDelivery(thread, eventId, "failed", fail(e)));
}

async function runSlash(v: string, thread: number): Promise<boolean> {
  const [cmd, ...rest] = v.slice(1).split(/\s+/);
  const rawArg = rest.join(" ").trim();
  const arg = rawArg.toLowerCase();
  const route = routeFor(cmd, getState().commands[thread] ?? []);
  await rt.enginesLoad;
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
  if (cmd === "roadmap") {
    showRoadmap(true);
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
