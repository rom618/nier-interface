import { useEffect, useState } from "react";
import { getSubAgentTranscript } from "../api/client";
import type { SubAgent, SubAgentStep } from "../api/types";
import { agentTokensTitle, fmtS, tok } from "../logic/format";
import { useCurrentAgents } from "../store/selectors";
import { set, useStore } from "../store/store";
import { useCurrent } from "../store/selectors";
import { FilesPanel } from "./FilesPanel";
import { IconAgent, IconLeft } from "./Icon";
import { IconBtn, Ind, useMobile, useNow } from "./Primitives";
import { TaskSection } from "./TaskList";

export const useThreadAgents = useCurrentAgents;

export function useAgentsOpen(): boolean {
  const mobile = useMobile();
  const agMode = useStore((s) => s.agMode);
  const agPhone = useStore((s) => s.agPhone);
  const agents = useThreadAgents();
  return mobile ? agPhone : agMode === "open" || (agMode === "auto" && agents.length > 0);
}

export function elapsedOf(a: SubAgent, now: number): number {
  return ((a.ended ?? now) - a.started) / 1000;
}

function ShellRow({ a, now }: { a: SubAgent; now: number }) {
  const running = a.state === "running";
  return (
    <div className="agr shell" data-shell={a.id}>
      <Ind mark={running ? "working" : "ok"} />
      <span className="agt">
        <span className="agn">{a.desc}</span>
        <span className="agm">
          {running ? "running" : "done"}, {fmtS(elapsedOf(a, now))}
        </span>
      </span>
    </div>
  );
}

function AgentRow({ a, now }: { a: SubAgent; now: number }) {
  if (a.kind === "shell") return <ShellRow a={a} now={now} />;
  return (
    <button className="agr" data-ag={a.id} onClick={() => set({ agSel: a.id, agPhone: false })}>
      <Ind mark={a.state === "running" ? "working" : a.state === "failed" ? "fail" : "ok"} />
      <span className="agt">
        <span className="agn">{a.desc}</span>
        <span className="agm">
          {a.model}, {fmtS(elapsedOf(a, now))}
          {a.tokens ? (
            <>
              {", "}
              <span className="agtok" title={agentTokensTitle(a)}>
                {tok(a.tokens)}
              </span>
            </>
          ) : null}
        </span>
      </span>
    </button>
  );
}

export function backgroundOrder(agents: SubAgent[]): SubAgent[] {
  return [...agents.filter((a) => a.kind === "shell"), ...agents.filter((a) => a.kind !== "shell")];
}

function AgentList({ agents, now }: { agents: SubAgent[]; now: number }) {
  const running = backgroundOrder(agents.filter((a) => a.state === "running"));
  const done = backgroundOrder(agents.filter((a) => a.state !== "running"));
  return (
    <>
      <div className="swg bgh">Background</div>
      {running.map((a) => (
        <AgentRow key={a.id} a={a} now={now} />
      ))}
      {!running.length && <div className="swg">Nothing running</div>}
      {done.length > 0 && (
        <details className="agdone">
          <summary>Finished ({done.length})</summary>
          {done.map((a) => (
            <AgentRow key={a.id} a={a} now={now} />
          ))}
        </details>
      )}
    </>
  );
}

export function AgentColumn() {
  const agents = useThreadAgents();
  const open = useAgentsOpen();
  const mobile = useMobile();
  const now = useNow(1000);
  const tab = useStore((s) => s.sideTab);
  const cur = useCurrent();
  return (
    <aside className="agcol" id="agcol" aria-label="Tasks and background">
      <button className="agstrip" id="agStrip" aria-label="Open tasks and background" onClick={() => set({ agMode: "open" })}>
        <IconAgent />
        <span className="en">{agents.filter((a) => a.state === "running").length}</span>
      </button>
      <div className="agin" hidden={!open}>
        <div className="agtop2">
          <div className="seg stabs" role="group" aria-label="Side column">
            <button id="tabAgents" aria-pressed={tab === "agents"} onClick={() => set({ sideTab: "agents" })}>
              Tasks &amp; background
            </button>
            <button id="tabFiles" aria-pressed={tab === "files"} onClick={() => set({ sideTab: "files" })}>
              Files
            </button>
          </div>
          <span className="sp" />
          <IconBtn id="agClose" aria-label="Collapse" onClick={() => set(mobile ? { agPhone: false, agSel: null } : { agMode: "closed", agSel: null })}>
            <IconLeft />
          </IconBtn>
        </div>
        <div id="agbody">
          {tab === "files" ? (
            cur && <FilesPanel topic={cur.topic.id} />
          ) : (
            <>
              {cur && <TaskSection thread={cur.thread.id} />}
              {agents.length ? <AgentList agents={agents} now={now} /> : <div className="swg">Nothing in the background</div>}
            </>
          )}
        </div>
      </div>
    </aside>
  );
}

export function MarginAgents() {
  const agents = useThreadAgents();
  const now = useNow(1000);
  const cur = useCurrent();
  return (
    <div className="mgL" id="mgL">
      {cur && <TaskSection thread={cur.thread.id} margin />}
      {agents.length > 0 && <AgentList agents={agents} now={now} />}
    </div>
  );
}

export function AgentView() {
  const sel = useStore((s) => s.agSel);
  const agents = useThreadAgents();
  const a = agents.find((x) => x.id === sel);
  const now = useNow(1000);
  const [steps, setSteps] = useState<SubAgentStep[]>([]);
  const [exp, setExp] = useState<Record<number, boolean>>({});
  const state = a?.state;

  useEffect(() => {
    if (!sel) return;
    let alive = true;
    const load = () =>
      getSubAgentTranscript(sel)
        .then((s) => alive && setSteps(s))
        .catch(() => undefined);
    setSteps([]);
    setExp({});
    void load();
    const t = state === "running" ? setInterval(load, 1500) : undefined;
    return () => {
      alive = false;
      if (t) clearInterval(t);
    };
  }, [sel, state]);

  useEffect(() => {
    if (sel && !a && agents.length) set({ agSel: null });
  }, [sel, a, agents.length]);

  if (!a) return null;
  return (
    <div className="agview" id="agview">
      <div className="agvin">
        <div className="agmeta">
          <Ind mark={a.state === "running" ? "working" : a.state === "failed" ? "fail" : "ok"} />
          {a.type}, {a.model}, {fmtS(elapsedOf(a, now))}
          {a.tokens ? (
            <>
              {", "}
              <span className="agtok" title={agentTokensTitle(a)}>
                {tok(a.tokens)}
              </span>
            </>
          ) : null}
        </div>
        <details className="task">
          <summary>Task</summary>
          <p>{a.prompt || "Run a background command."}</p>
        </details>
        <div className="agtr2">
          {steps.map((x, i) =>
            x.m ? (
              <p className="atx" key={i}>
                {x.m}
              </p>
            ) : (
              <div className="tr1" key={i}>
                <button className="trl" data-tx={i} onClick={() => setExp((e) => ({ ...e, [i]: !e[i] }))}>
                  <span className="tg">
                    {i === steps.length - 1 && a.state === "running" ? <i className="spin" /> : <span className="okc">{"\u2713"}</span>}
                  </span>
                  <span className="tnm">{x.tool}</span>
                  <span className="targ">{x.arg}</span>
                  <span className="tres">{x.res ?? ""}</span>
                </button>
                {exp[i] && <pre className="tout">{x.out}</pre>}
              </div>
            ),
          )}
          {a.state === "failed" && <p className="atx bad">Failed.</p>}
        </div>
      </div>
    </div>
  );
}
