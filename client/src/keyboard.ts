import { getState, set } from "./store/store";
import { drafts } from "./logic/drafts";
import { escAction, globalKeyAction, isTypingTarget, jumpIndex, letterKeys, typesIntoComposer } from "./logic/keys";
import { rowChoices } from "./logic/outbox";
import { choicesOf, cursorOf, initialForm, loneFree, refuseIndex, takesComment } from "./logic/promptForm";
import {
  backgroundIt,
  denyPrompt,
  interrupt,
  openAgents,
  openSlot,
  placeCurrent,
  reopenClosedSlot,
  openTriage,
  promptCommentEnter,
  promptCursor,
  promptFreeConfirm,
  promptTypeOther,
  promptLeaveField,
  promptPick,
  promptGo,
  promptConfirm,
  promptReviewMove,
  promptSelect,
  promptSubmit,
  runScript,
  setFind,
  setModal,
  toggleChat,
  toggleDetail,
  toggleMeta,
  showTasks,
  triBack,
  triPick,
  triRun,
  triSend,
  triSkip,
} from "./store/actions";
import { blockersOf, currentThread, currentTopicId } from "./store/selectors";

let lastEsc = 0;
let altTimer: ReturnType<typeof setTimeout> | undefined;

let ctrlTimer: ReturnType<typeof setTimeout> | undefined;

function ctrlHold(on: boolean) {
  clearTimeout(ctrlTimer);
  if (on) ctrlTimer = setTimeout(() => altOn(true), 400);
}

function altOn(on: boolean) {
  set({ alt: on });
  clearTimeout(altTimer);
  if (on) altTimer = setTimeout(() => set({ alt: false }), 2500);
}

function jumpMessage(dir: -1 | 1) {
  const th = document.getElementById("thread");
  if (!th) return;
  const base = th.getBoundingClientRect().top;
  const tops = Array.from(th.querySelectorAll<HTMLElement>(".msg.user")).map((el) => el.getBoundingClientRect().top - base + th.scrollTop);
  const i = jumpIndex(tops, th.scrollTop, dir);
  th.scrollTop = i === null ? th.scrollHeight : tops[i];
  th.dispatchEvent(new Event("scroll"));
}

export function promptKey(e: KeyboardEvent): boolean {
  const s = getState();
  const topic = currentTopicId(s);
  const list = blockersOf(s, topic);
  const n = list.length;
  const form = (topic !== null && s.forms[topic]) || initialForm();
  const k = e.key;
  const target = e.target as HTMLElement | null;
  const field = !!target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA");
  const take = (run: () => void) => {
    e.preventDefault();
    run();
    return true;
  };
  if (k === "Enter" && (e.ctrlKey || e.metaKey)) return take(promptSubmit);
  if (e.ctrlKey || e.metaKey || e.altKey) return false;
  if (k === "Escape") return take(() => denyPrompt(true));
  if (k === "Tab") {
    const only = n === 1 && !list[0].form?.multi ? list[0] : null;
    if (only && takesComment(only) && !e.shiftKey) return take(() => (field ? promptLeaveField(false) : document.querySelector<HTMLElement>("#prompt .pcom")?.focus()));
    return take(() => promptGo(e.shiftKey ? -1 : 1));
  }
  if (!field && (k === "ArrowRight" || k === "ArrowLeft")) return take(() => promptGo(k === "ArrowRight" ? 1 : -1));
  if (form.idx >= n) {
    if (k === "ArrowDown" || k === "ArrowUp") return take(() => promptReviewMove(k === "ArrowDown" ? 1 : -1));
    if (k === "Enter") return take(promptSubmit);
    if (k === "1") return take(promptSubmit);
    if (k === "2") return take(() => denyPrompt(true));
    return false;
  }
  const item = list[form.idx];
  if (item.kind === "script") {
    const onBtn = !!target && target.tagName === "BUTTON";
    if (k === "Enter" && !onBtn && !item.run) return take(() => void runScript(item));
    return false;
  }
  if (field) {
    const fld = target as HTMLTextAreaElement;
    const lineH = typeof getComputedStyle === "function" ? parseFloat(getComputedStyle(fld).lineHeight) : NaN;
    const wrapped = Number.isFinite(lineH) && fld.clientHeight > lineH * 1.8;
    const firstLine = !fld.value.slice(0, fld.selectionStart ?? 0).includes("\n") && (!wrapped || fld.selectionStart === 0);
    const atEnd = fld.selectionStart === fld.value.length && fld.selectionEnd === fld.value.length;
    if (k === "ArrowUp" && firstLine) return take(() => promptLeaveField(true));
    if (k === "ArrowDown" && atEnd && !target?.classList.contains("pcom")) return take(() => promptLeaveField(false, true));
    if (k === "Enter" && !e.shiftKey) return take(() => (target?.classList.contains("pcom") ? promptCommentEnter() : promptFreeConfirm()));
    return false;
  }
  if (k === "ArrowDown" || k === "ArrowUp") return take(() => promptCursor(k === "ArrowDown" ? 1 : -1));
  const refuse = refuseIndex(item);
  if (item.kind === "permission" && k === "4" && choicesOf(item).length < 4 && refuse >= 0) return take(() => promptPick(refuse));
  if (!loneFree(item) && /^[1-9]$/.test(k) && Number(k) <= choicesOf(item).length) return take(() => promptPick(Number(k) - 1));
  if (k === "Enter") return take(promptConfirm);
  if (k === " " && !loneFree(item)) return take(() => promptSelect(cursorOf(form, item)));
  if (k.length === 1 && cursorOf(form, item) < choicesOf(item).length && (item.form || item.kind === "question")) return take(() => promptTypeOther(k));
  return false;
}

function triKey(e: KeyboardEvent) {
  const s = getState();
  const tri = s.triage;
  if (!tri) return;
  const k = e.key;
  if (tri.review) {
    if (k === "ArrowLeft" || k === "Backspace") triBack();
    return;
  }
  const item = s.items.find((t) => t.id === tri.queue[tri.i]);
  if (!item) return;
  if (k === "s") return triSkip();
  if (k === "ArrowLeft" || k === "Backspace") return triBack();
  if (item.kind === "script") {
    if (k === "r" || k === "Enter") {
      e.preventDefault();
      void triRun();
    }
    return;
  }
  if (k === "Enter") {
    e.preventDefault();
    triPick(0);
    return;
  }
  const lk = letterKeys(rowChoices(item).map((c) => c.label));
  const i = lk.indexOf(k.toLowerCase());
  if (i > -1) triPick(i);
}

function railKey(e: KeyboardEvent): boolean {
  const s = getState();
  if (!s.rail || s.modal || e.ctrlKey || e.metaKey || e.altKey) return false;
  const k = e.key;
  const rows = Array.from(document.querySelectorAll<HTMLElement>("#rb .ri"));
  if (k === "j" || k === "k") {
    if (!rows.length) return false;
    const ids = rows.map((r) => Number(r.dataset.id));
    let idx = s.railCur === null ? -1 : ids.indexOf(s.railCur);
    idx = k === "j" ? Math.min(ids.length - 1, idx + 1) : Math.max(0, idx < 0 ? 0 : idx - 1);
    set({ railCur: ids[idx] });
    requestAnimationFrame(() => document.querySelector(`#rb .ri[data-id="${ids[idx]}"]`)?.scrollIntoView({ block: "nearest" }));
    return true;
  }
  if (s.railCur === null) return false;
  const item = s.items.find((t) => t.id === s.railCur);
  if (!item || item.closed) return false;
  if (k === "Enter") {
    set({ openItemId: s.openItemId === item.id ? null : item.id });
    return true;
  }
  if (s.openItemId === item.id && !s.picks[item.id]) {
    const b = document.querySelector<HTMLButtonElement>(`#rb .ri[data-id="${item.id}"] [data-k="${k.toLowerCase()}"]`);
    if (b) {
      e.preventDefault();
      b.click();
      return true;
    }
  }
  return false;
}

function typeIntoComposer(e: KeyboardEvent, target: HTMLElement | null): boolean {
  const box = document.getElementById("msgbox") as HTMLTextAreaElement | null;
  if (!box || box.offsetParent === null) return false;
  const go = typesIntoComposer(e, {
    typing: isTypingTarget(target),
    overlay: getState().modal !== null || !!document.querySelector('[role="menu"], [role="dialog"]'),
    onButton: !!target?.closest('button, a[href], [role="button"], [role="radio"], [role="checkbox"], [role="tab"], [role="menuitem"]'),
    boxEmpty: !box.value.trim(),
  });
  if (!go) return false;
  box.focus();
  box.setSelectionRange(box.value.length, box.value.length);
  return true;
}

function onKeyDown(e: KeyboardEvent) {
  const s = getState();
  const target = e.target as HTMLElement | null;
  const modalOpen = s.modal !== null;
  const hasPrompt = blockersOf(s, currentTopicId(s)).length > 0;
  const inComposer = target?.id === "msgbox";

  if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && hasPrompt && !modalOpen && !inComposer) {
    e.preventDefault();
    promptSubmit();
    return;
  }
  if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && s.modal === "triage" && s.triage?.review) {
    e.preventDefault();
    void triSend();
    return;
  }
  if (e.key === "Alt" && !e.repeat) {
    altOn(true);
    return;
  }
  if (e.key === "Control") {
    if (!e.repeat && !e.altKey && !e.shiftKey && !e.metaKey) ctrlHold(true);
    return;
  }
  ctrlHold(false);

  if (e.key === "Escape") {
    const cur = currentThread(s);
    const now = Date.now();
    const value = inComposer ? (target as HTMLTextAreaElement).value : drafts.get(cur?.thread.id ?? null);
    const working = !!cur && (!!s.activity[cur.thread.id]?.running || s.workers[cur.thread.id] === "working");
    const act = escAction({
      menuOpen: !!document.getElementById("ac"),
      modalOpen,
      agentView: !!s.agSel,
      promptShown: hasPrompt, inBox: inComposer,
      working,
      shell: s.shell,
      boxEmpty: !value.trim(),
      doubleEsc: now - lastEsc < 700,
    });
    if (act === "back") set({ agSel: null });
    else if (act === "closeModal") {
      set({ triage: null });
      setModal(null);
    } else if (act === "denyPrompt") denyPrompt();
    else if (act === "interrupt") interrupt();
    else if (act === "exitShell") set({ shell: false });
    else if (act === "clearDraft") window.dispatchEvent(new CustomEvent("nier-fill-composer", { detail: "" }));
    else if (act === "rewind") setModal("rewind");
    else if (act === "blur") {
      if (inComposer) target?.blur();
      lastEsc = now;
      return;
    }
    lastEsc = act === "clearDraft" || act === "rewind" ? 0 : lastEsc;
    return;
  }

  const agents = s.current === null ? [] : (s.subagents[s.current] ?? []);
  const action = globalKeyAction(e, {
    typing: isTypingTarget(target),
    inComposer,
    modalOpen,
    chatView: s.view === "chat",
    triage: s.modal === "triage",
  });

  if (action?.type === "slot" && e.altKey) {
    e.preventDefault();
    if (modalOpen) setModal(null);
    openSlot(action.index);
    return;
  }
  if (action?.type === "chat" && e.altKey) {
    e.preventDefault();
    toggleChat();
    return;
  }
  if (action?.type === "tasks" && e.altKey) {
    e.preventDefault();
    showTasks();
    return;
  }
  if (action?.type === "meta") {
    e.preventDefault();
    toggleMeta();
    return;
  }
  if (action?.type === "jump") {
    e.preventDefault();
    jumpMessage(action.dir);
    return;
  }
  if (action?.type === "placeSlot") {
    e.preventDefault();
    placeCurrent(action.index);
    return;
  }

  if (e.ctrlKey || e.metaKey) {
    if (typeIntoComposer(e, target)) return;
    if (!action) return;
    if (action.type === "killLine") return;
    e.preventDefault();
    if (action.type === "switcher") setModal("switcher");
    else if (action.type === "detail") toggleDetail();
    else if (action.type === "history") setModal("history");
    else if (action.type === "find") {
      setFind(true);
      document.getElementById("findInput")?.focus();
    }
    else if (action.type === "background") backgroundIt();
    else if (action.type === "reopenSlot") reopenClosedSlot();
    return;
  }

  if (s.modal === "triage") {
    triKey(e);
    return;
  }
  if (hasPrompt && !modalOpen && !isTypingTarget(target) && !e.altKey && !target?.closest("#prompt")) {
    if (promptKey(e)) return;
  }
  if (!isTypingTarget(target) && railKey(e)) return;
  if (typeIntoComposer(e, target)) return;
  if (!action) return;
  if (action.type === "chat") toggleChat();
  else if (action.type === "triage") openTriage();
  else if (action.type === "switcher") {
    e.preventDefault();
    setModal("switcher");
  } else if (action.type === "help") setModal("help");
  else if (action.type === "agents" && agents.length) openAgents();
}

export function installKeyboard(): () => void {
  const up = (e: KeyboardEvent) => {
    if (e.key === "Alt") altOn(false);
    if (e.key === "Control") {
      ctrlHold(false);
      altOn(false);
    }
  };
  const blur = () => {
    ctrlHold(false);
    altOn(false);
  };
  const early = (e: KeyboardEvent) => {
    if (e.key !== "Control") ctrlHold(false);
  };
  window.addEventListener("keydown", early, true);
  document.addEventListener("keydown", onKeyDown);
  document.addEventListener("keyup", up);
  window.addEventListener("blur", blur);
  return () => {
    window.removeEventListener("keydown", early, true);
    document.removeEventListener("keydown", onKeyDown);
    document.removeEventListener("keyup", up);
    window.removeEventListener("blur", blur);
  };
}
