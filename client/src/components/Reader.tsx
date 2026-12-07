import { useEffect, useMemo, useRef, useState } from "react";
import type { ReaderCommit, ReaderEntry, ReaderHit, ReaderIndex, ReaderPage, ReaderRepo } from "../api/types";
import { BRIQUES_INTRO, commitAge, hasHeading, resolveLink, shortTag, statusTone } from "../logic/reader";
import { askToChange, closeReader, followLink, loadIndex, loadLog, openPage, openReader, refreshRepo, runSearch, showPageList } from "../store/reader";
import { loadLocal, saveLocal, useStore } from "../store/store";
import { IconBook, IconLeft, IconRefresh, IconSearch } from "./Icon";
import { Md, type PageLink } from "./Md";
import { Btn, IconBtn, useMobile } from "./Primitives";

function Status({ status }: { status?: string | null }) {
  if (!status) return null;
  return <span className={`rstat ${statusTone(status)}`}>{status}</span>;
}

function Tags({ entry }: { entry: ReaderEntry }) {
  if (!entry.audience && !entry.tools?.length) return null;
  return (
    <span className="rtags">
      {entry.audience && (
        <span className="rstat aud" title={`Who it is for: ${entry.audience}`}>
          {shortTag(entry.audience)}
        </span>
      )}
      {entry.tools?.map((t) => (
        <span key={t} className="rstat tool">
          {t}
        </span>
      ))}
    </span>
  );
}

function EntryRow({ entry, current, oneLine, onOpen }: { entry: ReaderEntry; current: string | null; oneLine: boolean; onOpen: (path: string) => void }) {
  const open = current === entry.path || entry.children.some((c) => c.path === current);
  return (
    <li>
      <button className="rrow" data-path={entry.path} aria-current={current === entry.path ? "page" : undefined} onClick={() => onOpen(entry.path)}>
        <span className="rt">
          <b>{entry.title}</b>
          <Status status={entry.status} />
        </span>
        {entry.summary && (
          <span className={oneLine ? "rs line" : "rs"} title={oneLine ? entry.summary : undefined}>
            {entry.summary}
          </span>
        )}
        <Tags entry={entry} />
      </button>
      {open && entry.children.length > 0 && (
        <ul className="rkids">
          {entry.children.map((c) => (
            <li key={c.path}>
              <button className="rrow kid" data-path={c.path} title={c.summary ?? undefined} aria-current={current === c.path ? "page" : undefined} onClick={() => onOpen(c.path)}>
                {c.title}
              </button>
            </li>
          ))}
        </ul>
      )}
    </li>
  );
}

const OPEN_KEY = "nier-reader-open";

function loadOpen(): Set<string> {
  try {
    return new Set(JSON.parse(loadLocal(OPEN_KEY) ?? "[]") as string[]);
  } catch {
    return new Set();
  }
}

function Nav({ repo, info, index, current, hits, q, onOpen }: { repo: string; info: ReaderRepo | undefined; index: ReaderIndex | undefined; current: string | null; hits: ReaderHit[] | null; q: string; onOpen: (path: string) => void }) {
  const [opened, setOpened] = useState<Set<string>>(loadOpen);
  const [shut, setShut] = useState<Set<string>>(() => new Set());
  useEffect(() => setShut(new Set()), [current]);
  const toggle = (key: string, on: boolean) => {
    setShut((cur) => {
      const next = new Set(cur);
      if (on) next.delete(key);
      else next.add(key);
      return next;
    });
    setOpened((cur) => {
      if (cur.has(key) === on) return cur;
      const next = new Set(cur);
      if (on) next.add(key);
      else next.delete(key);
      saveLocal(OPEN_KEY, JSON.stringify([...next]));
      return next;
    });
  };
  if (hits !== null && q.trim().length >= 2) {
    return (
      <ul className="rlist" id="readerHits">
        {!hits.length && <li className="rempty">No match</li>}
        {hits.map((h) => (
          <li key={h.path}>
            <button className="rrow" data-path={h.path} aria-current={current === h.path ? "page" : undefined} onClick={() => onOpen(h.path)}>
              <span className="rt">
                <b>{h.title}</b>
              </span>
              <span className="rs path">{h.path}</span>
              {h.snippet && <span className="rs">{h.snippet}</span>}
            </button>
          </li>
        ))}
      </ul>
    );
  }
  if (info && !info.available) return <p className="note bad">The folder of {repo} is missing on this machine</p>;
  if (!index) return <p className="note">Loading</p>;
  const briques = info?.kind === "briques";
  return (
    <>
      {briques && (
        <p className="note rintro" id="readerIntro">
          {BRIQUES_INTRO}
        </p>
      )}
      {index.sections.map((sec) => (
        <SectionFold
          key={sec.id}
          id={sec.id}
          title={sec.title}
          count={sec.entries.length}
          open={opened.has(`${repo}:${sec.id}`) || (!shut.has(`${repo}:${sec.id}`) && !!current && sec.entries.some((e) => e.path === current || e.children.some((c) => c.path === current)))}
          onToggle={(on) => toggle(`${repo}:${sec.id}`, on)}
        >
          {!sec.entries.length && <p className="rempty">Nothing here</p>}
          <ul className="rlist">
            {sec.entries.map((e) => (
              <EntryRow key={`${sec.id}:${e.title}:${e.path}`} entry={e} current={current} oneLine={briques} onOpen={onOpen} />
            ))}
          </ul>
        </SectionFold>
      ))}
    </>
  );
}

function SectionFold({ id, title, count, open, onToggle, children }: { id: string; title: string; count: number; open: boolean; onToggle: (on: boolean) => void; children: React.ReactNode }) {
  return (
    <section className={`rsec${open ? " open" : ""}`} data-section={id}>
      <h3>
        <button className="rfold" aria-expanded={open} onClick={() => onToggle(!open)}>
          <span className="rchev" aria-hidden="true" />
          {title}
          <span className="rcount">{count}</span>
        </button>
      </h3>
      {open && children}
    </section>
  );
}

function FrontHeader({ page }: { page: ReaderPage }) {
  const front = page.front;
  const title = !hasHeading(page.text);
  if (!title && !front?.name && !front?.summary) return null;
  return (
    <header className="rfront" id="readerFront">
      {title && <h1 className="rtitle">{page.title}</h1>}
      {front?.name && <span className="rstat">{front.name}</span>}
      {front?.summary && <p className="rsum">{front.summary}</p>}
    </header>
  );
}

function Changes({ log }: { log: ReaderCommit[] | undefined }) {
  const mobile = useMobile();
  const now = Date.now();
  if (!log?.length) return null;
  return (
    <details className="rlog" id="readerLog" open={!mobile}>
      <summary>Recent changes</summary>
      <ul>
        {log.map((c) => (
          <li key={c.hash}>
            <span className="rsub">{c.subject}</span>
            <span className="rage">{commitAge(c.date, now)}</span>
          </li>
        ))}
      </ul>
    </details>
  );
}

export function Reader() {
  const r = useStore((s) => s.reader);
  const [draft, setDraft] = useState(r.q);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const index = r.indexes[r.repo];
  const log = r.logs[r.repo];
  const repos = r.repos ?? [];
  const info = repos.find((x) => x.name === r.repo);
  const briques = info?.kind === "briques";

  useEffect(() => {
    if (!r.repo) return;
    void loadIndex(r.repo);
    void loadLog(r.repo);
  }, [r.repo]);

  useEffect(() => setDraft(r.q), [r.q, r.repo]);

  const link: PageLink = useMemo(
    () => (href) => {
      if (!r.path) return null;
      const t = resolveLink(r.path, href);
      return t?.kind === "page" ? () => void followLink(href) : null;
    },
    [r.path],
  );

  const onSearch = (v: string) => {
    setDraft(v);
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => void runSearch(v), 200);
  };

  const open = (path: string) => void openPage(r.repo, path);

  return (
    <section className="view reader" id="v-reader" data-pane={r.pane}>
      <div className="rpanel">
        <div className="rhead">
          <IconBtn id="readerBack" aria-label="Back to conversation" onClick={closeReader}>
            <IconLeft />
          </IconBtn>
          <h2>Nier reader</h2>
          {repos.length > 1 && (
            <div className="seg" role="group" aria-label="Repository">
              {repos.map(({ name }) => (
                <button key={name} data-repo={name} aria-pressed={r.repo === name} onClick={() => void openReader(name)}>
                  {name}
                </button>
              ))}
            </div>
          )}
          <Btn small id="readerRefresh" loading={r.refreshing} onClick={() => void refreshRepo()}>
            <IconRefresh />
            Refresh
          </Btn>
        </div>
        {r.refreshNote && (
          <p className="note rnote" id="readerNote" role="status">
            {r.refreshNote}
          </p>
        )}
        <Changes log={log} />
        {r.indexError && <p className="note bad">{r.indexError}</p>}
        {r.repos && !r.repos.length && <p className="note">No repository configured (NIER_READER_REPOS)</p>}
        <div className="rbody">
          <nav className="rnav" aria-label="Pages">
            <label className="rsearch">
              <IconSearch />
              <input id="readerSearch" type="search" placeholder="Search" aria-label="Search pages" value={draft} onChange={(e) => onSearch(e.target.value)} />
            </label>
            <Nav repo={r.repo} info={info} index={index} current={r.path} hits={r.hits} q={r.q} onOpen={open} />
          </nav>
          <article className="rpage" aria-label="Page">
            <div className="rph">
              <IconBtn id="readerList" className="rlistbtn" aria-label="Pages" onClick={showPageList}>
                <IconLeft />
              </IconBtn>
              {r.path ? (
                <>
                  <span className="rpath" id="readerPath" title={`${r.repo}/${r.path}`}>
                    {r.repo}/{r.path}
                  </span>
                  <Btn small id="askChange" title={briques ? "Briques are managed by the concierge and replaced on update: the change goes through the conciergerie" : undefined} onClick={() => void askToChange()}>
                    {briques ? "Propose a change" : "Ask to change this"}
                  </Btn>
                </>
              ) : (
                <span className="rpath">
                  <IconBook />
                </span>
              )}
            </div>
            {r.loadingPage && !r.page && <p className="note">Loading</p>}
            {r.pageError && (
              <p className="note bad" id="readerError">
                {r.pageError}
              </p>
            )}
            {r.page && r.page.path === r.path && !r.pageError && (
              <div className="rdoc" id="readerDoc">
                <FrontHeader page={r.page} />
                <Md source={r.page.text} link={link} />
              </div>
            )}
            {!r.path && !r.pageError && <p className="note">{briques ? "Pick a brique to read what it does" : "Pick a page"}</p>}
          </article>
        </div>
      </div>
    </section>
  );
}
