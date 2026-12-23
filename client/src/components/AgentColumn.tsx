import { useEffect, useState } from "react";
import { getSubAgentTranscript } from "../api/client";
import type { SubAgent, SubAgentStep } from "../api/types";
import { agentTimeTitle, buildTree, findNode, runs, type AgentNode } from "../logic/agentTree";
import { useCurrentAgents } from "../store/selectors";
import { set, useStore } from "../store/store";
import { useCurrent, useSideView } from "../store/selectors";
import { showSide } from "../store/actions";
import { AgentEntry, AgentMeta, AgentTable, markOf, openAgent } from "./AgentRows";
import { FilesPanel } from "./FilesPanel";
import { IconLeft } from "./Icon";
import { IconBtn, Ind, useMobile, useNow } from "./Primitives";
import { TaskSection } from "./TaskList";

export const useThreadAgents = useCurrentAgents;

export function useAgentsOpen(): boolean {
  const mobile = useMobile();
  const agPhone = useStore((s) => s.agPhone);
  return !mobile || agPhone;
}

function shellsFirst(nodes: AgentNode[]): AgentNode[] {
  return [...nodes.filter((n) => n.a.kind === "shell"), ...nodes.filter((n) => n.a.kind !== "shell")];
}

function AgentList({ agents, now }: { agents: SubAgent[]; now: number }) {
  const roots = buildTree(agents);
  const running = shellsFirst(roots.filter(runs));
  const done = shellsFirst(roots.filter((n) => !runs(n)));
  return (
    <>
      <div className="swg bgh">Background</div>
      {running.map((n) => (
        <AgentEntry key={n.a.id} node={n} now={now} />
      ))}
      {!running.length && <div className="swg">Nothing running</div>}
      {done.length > 0 && (
        <details className="agdone">
          <summary>Finished ({done.length})</summary>
          {done.map((n) => (
            <AgentEntry key={n.a.id} node={n} now={now} />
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
  const tab = useSideView();
  const cur = useCurrent();
  return (
    <aside className="agcol" id="agcol" aria-label="Tasks and background">
      <div className="agin" hidden={!open}>
        <div className="agtop2">
          <div className="seg stabs" role="group" aria-label="Side column">
            <button id="tabAgents" aria-pressed={tab === "agents"} onClick={() => showSide("agents")}>
              Tasks &amp; background
            </button>
            <button id="tabFiles" aria-pressed={tab === "files"} onClick={() => showSide("files")}>
              Files
            </button>
          </div>
          <span className="sp" />
          {mobile && (
            <IconBtn id="agClose" aria-label="Collapse" onClick={() => set({ agPhone: false, agSel: null })}>
              <IconLeft />
            </IconBtn>
          )}
        </div>
        <div id="agbody">
          {tab === "files" ? (
            cur && <FilesPanel topic={cur.topic.id} />
          ) : (
            <>
              {cur && <TaskSection thread={cur.thread.id} topic={cur.topic.id} />}
              {agents.length ? <AgentList agents={agents} now={now} /> : <div className="swg">Nothing in the background</div>}
            </>
          )}
        </div>
      </div>
    </aside>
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
  const parent = agents.find((x) => x.id === a.parent);
  const children = findNode(buildTree(agents), a.id)?.children ?? [];
  return (
    <div className="agview" id="agview">
      <div className="agvin">
        <div className="agmeta" title={agentTimeTitle(a, now)}>
          <Ind mark={markOf(a)} />
          {a.type} {"\u00b7"} <AgentMeta a={a} now={now} />
        </div>
        {parent && (
          <div className="agfrom">
            Launched by{" "}
            <button type="button" onClick={() => openAgent(parent.id)}>
              {parent.desc}
            </button>
          </div>
        )}
        {children.length > 0 && <AgentTable nodes={children} now={now} />}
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
