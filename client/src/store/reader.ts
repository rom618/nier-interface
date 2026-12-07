import * as api from "../api/client";
import type { ReaderRepo } from "../api/types";
import { askDraft, parseDocPage, refreshNote, resolveLink } from "../logic/reader";
import { openChatWith, toast } from "./actions";
import { type ReaderState, getState, initialReader, set } from "./store";

const msg = (e: unknown) => (e instanceof Error ? e.message : String(e));

function patch(p: Partial<ReaderState>) {
  set((s) => ({ reader: { ...s.reader, ...p } }));
}

let pageSeq = 0;
let searchSeq = 0;
let indexSeq = 0;

export async function loadIndex(repo: string) {
  const seq = ++indexSeq;
  try {
    const index = await api.readerIndex(repo);
    set((s) => ({ reader: { ...s.reader, indexes: { ...s.reader.indexes, [repo]: index }, indexError: seq === indexSeq ? null : s.reader.indexError } }));
  } catch (e) {
    if (seq === indexSeq) patch({ indexError: msg(e) });
  }
}

export async function loadLog(repo: string) {
  try {
    const log = await api.readerLog(repo);
    set((s) => ({ reader: { ...s.reader, logs: { ...s.reader.logs, [repo]: log } } }));
  } catch {
    return;
  }
}

export async function openPage(repo: string, path: string, pane: "list" | "page" = "page") {
  const seq = ++pageSeq;
  patch({ repo, path, loadingPage: true, pageError: null, pane });
  try {
    const page = await api.readerPage(repo, path);
    if (seq === pageSeq) patch({ page, loadingPage: false });
  } catch (e) {
    if (seq === pageSeq) patch({ page: null, loadingPage: false, pageError: msg(e) });
  }
}

export async function loadRepos(): Promise<ReaderRepo[]> {
  const known = getState().reader.repos;
  if (known) return known;
  try {
    const repos = await api.readerRepos();
    patch({ repos });
    return repos;
  } catch (e) {
    patch({ indexError: msg(e) });
    return [];
  }
}

function kindOf(repo: string) {
  return getState().reader.repos?.find((r) => r.name === repo)?.kind;
}

export async function openReader(repo?: string, path?: string) {
  set({ view: "reader", modal: null });
  const repos = await loadRepos();
  const known = getState().reader;
  const name = repo ?? (known.repo || repos[0]?.name);
  if (!name) return;
  const sameRepo = known.repo === name;
  patch({ repo: name, q: sameRepo ? known.q : "", hits: sameRepo ? known.hits : null, refreshNote: null, indexError: null, ...(path ? {} : { pane: "list" as const }) });
  void loadIndex(name);
  void loadLog(name);
  if (path) await openPage(name, path);
  else if (!(sameRepo && known.page)) patch({ path: null, page: null, pageError: null });
}

export function closeReader() {
  set({ view: "chat" });
}

export function toggleReader() {
  if (getState().view === "reader") closeReader();
  else void openReader();
}

export function showPageList() {
  patch({ pane: "list" });
}

export async function openDocPage(docPage: string) {
  const ref = parseDocPage(docPage, await loadRepos());
  if (!ref) {
    toast(`Cannot open ${docPage}`);
    return;
  }
  await openReader(ref.repo, ref.path);
}

export async function followLink(href: string): Promise<boolean> {
  const { repo, path } = getState().reader;
  if (!path) return false;
  const target = resolveLink(path, href);
  if (target?.kind !== "page") return false;
  await openPage(repo, target.path);
  return true;
}

export async function runSearch(q: string) {
  const seq = ++searchSeq;
  patch({ q });
  if (q.trim().length < 2) {
    patch({ hits: null });
    return;
  }
  try {
    const hits = await api.readerSearch(getState().reader.repo, q.trim());
    if (seq === searchSeq) patch({ hits });
  } catch (e) {
    if (seq === searchSeq) patch({ hits: [], indexError: msg(e) });
  }
}

export async function refreshRepo() {
  const { repo, path } = getState().reader;
  patch({ refreshing: true, refreshNote: null });
  try {
    const out = await api.readerRefresh(repo);
    patch({ refreshNote: refreshNote(kindOf(repo), out) });
  } catch (e) {
    patch({ refreshNote: `Could not update: ${msg(e)}` });
  }
  patch({ refreshing: false });
  await Promise.all([loadIndex(repo), loadLog(repo)]);
  if (path) await openPage(repo, path);
  const q = getState().reader.q;
  if (q.trim().length >= 2) await runSearch(q);
}

export async function askToChange() {
  const { repo, path } = getState().reader;
  if (!path) return;
  await openChatWith(askDraft(repo, path, kindOf(repo)));
}

export function resetReader() {
  set({ reader: initialReader });
}
