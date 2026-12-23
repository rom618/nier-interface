import { Fragment, memo, useEffect, useMemo, useState } from "react";
import { type Block, type ToolLine, answersSummary, appTooltip, failedStamp, lastBlockOfItem, resultsSummary } from "../logic/events";
import { RunAgain } from "./RunAgain";
import { editFailed, openThread, resumeFullContext, retrySend } from "../store/actions";
import { useCaps } from "../store/selectors";
import { canResume, lastSwapKey, resumeLabel, swapLine } from "../logic/engines";
import { eventIdOfKey } from "../logic/split";
import { LinkBtn } from "./Primitives";
import { set, useStore } from "../store/store";
import { Md } from "./Md";
import { MsgMenu } from "./MsgMenu";
import { ImageStrip } from "./Images";
import { imagePaths, splitImages } from "../logic/images";
import { findThread } from "../logic/threads";
import { blockKeyOf } from "../logic/searchAll";
import type { ShellOutputBody } from "../api/types";

function ToolRow({ line, open, onToggle, detail }: { line: ToolLine; open: boolean; onToggle: () => void; detail: boolean }) {
  const r = line.result;
  const shown = open || detail;
  return (
    <li className={shown ? "open" : ""}>
      <button className="trl" onClick={onToggle}>
        <span className="tg">{r ? r.ok ? <span className="okc">{"\u2713"}</span> : <span className="bad">{"\u2715"}</span> : <i className="spin" />}</span>
        <span className="tnm">{line.call.name}</span>
        <span className="targ">{line.call.arg}</span>
        <span className="tres">{r?.res ?? ""}</span>
      </button>
      <pre className="to">{r?.out ?? ""}</pre>
    </li>
  );
}

const SHELL_FOLD_LINES = 20;

function ShellOut({ output }: { output: ShellOutputBody }) {
  const [all, setAll] = useState(false);
  const stdout = output.stdout.replace(/\s+$/, "");
  const stderr = output.stderr.replace(/\s+$/, "");
  const lines = (stdout ? stdout.split("\n").length : 0) + (stderr ? stderr.split("\n").length : 0);
  const folded = lines > SHELL_FOLD_LINES && !all;
  return (
    <div className="shout">
      {output.cwd && (
        <div className="shcwd" title="Folder the command ran in">
          in {output.cwd}
        </div>
      )}
      <div className={`shbody${folded ? " fold" : ""}`}>
        {stdout && <pre className="shso">{stdout}</pre>}
        {stderr && <pre className="shse">{stderr}</pre>}
        {!stdout && !stderr && <div className="shnone">(no output)</div>}
      </div>
      {lines > SHELL_FOLD_LINES && (
        <LinkBtn className="shmore" onClick={() => setAll(!all)}>
          {all ? "Show less" : `Show all ${lines} lines`}
        </LinkBtn>
      )}
    </div>
  );
}

function SwapMarker({ block, thread, engine }: { block: Extract<Block, { type: "marker" }>; thread: number | null; engine: string | undefined }) {
  const caps = useCaps();
  return (
    <div className="marker" data-kind="swap">
      <span>{swapLine(block.text, block.ts)}</span>
      {thread !== null && canResume(caps, block.sessionId, block.engine, engine) && (
        <LinkBtn data-act="resume-full" onClick={() => void resumeFullContext(thread)}>
          {resumeLabel(block.tokens)}
        </LinkBtn>
      )}
    </div>
  );
}

function ToolsBlock({ tools, detail }: { tools: ToolLine[]; detail: boolean }) {
  const [openIds, setOpen] = useState<Record<string, boolean>>({});
  const agents = tools.filter((t) => t.call.agent).length;
  const cmds = tools.length - agents;
  const label = `ran ${cmds} command${cmds === 1 ? "" : "s"}${agents ? `, ${agents} sub-agents` : ""}`;
  return (
    <details className="tools" open={detail || undefined} key={String(detail)}>
      <summary>{label}</summary>
      <ul>
        {tools.map((t) => (
          <ToolRow
            key={t.call.call_id}
            line={t}
            detail={detail}
            open={!!openIds[t.call.call_id]}
            onToggle={() => setOpen((o) => ({ ...o, [t.call.call_id]: !o[t.call.call_id] }))}
          />
        ))}
      </ul>
    </details>
  );
}

function FlowBlock({ block, again }: { block: Extract<Block, { type: "flow" }>; again: boolean }) {
  const detail = useStore((s) => s.detail);
  const sudo = useStore((s) => s.items.find((i) => i.id === block.itemId)?.sudo ?? false);
  const st = block.state;
  if (block.fail) {
    return (
      <div className="fl" data-fid={block.itemId}>
        <div className="fh bad">
          <span className="bad">{"\u2715"}</span> {block.line} <span className="fst">{st}</span>
        </div>
        <pre className="out bad">{block.log.slice(-3).join("\n")}</pre>
        {again && <RunAgain id={block.itemId} sudo={sudo} />}
      </div>
    );
  }
  if (block.log.length) {
    return (
      <div className="fl" data-fid={block.itemId}>
        <details className="logd" open={detail || undefined} key={String(detail)}>
          <summary>
            <span className="okc">{"\u2713"}</span> {block.line} <span className="fst">{st}</span>
          </summary>
          <pre>{block.log.join("\n")}</pre>
        </details>
      </div>
    );
  }
  return (
    <div className="fl" data-fid={block.itemId}>
      <div className="fh">
        <span className="okc">{"\u2713"}</span> {block.line} <span className="fst">{st}</span>
      </div>
    </div>
  );
}

function LateStamp({ label }: { label: "sending" | "queued" }) {
  const [late, setLate] = useState(false);
  useEffect(() => {
    const t = setTimeout(() => setLate(true), 1000);
    return () => clearTimeout(t);
  }, []);
  return late ? <div className={`stamp ${label}`}>{label}</div> : null;
}

function FailedStamp({ error, onRetry, onEdit }: { error: string | undefined; onRetry: () => void; onEdit?: () => void }) {
  return (
    <div className="stamp failed" role="alert">
      <span>{failedStamp(error)}</span>
      <button className="retry" onClick={onRetry}>
        {error?.startsWith("not delivered") ? "Resend" : "Retry"}
      </button>
      {onEdit && (
        <button className="editsend" onClick={onEdit}>
          Edit
        </button>
      )}
    </div>
  );
}

export const Blocks = memo(function Blocks({
  blocks,
  detail,
  waiting,
  threadId,
}: {
  blocks: Block[];
  detail: boolean;
  waiting?: Set<string>;
  threadId?: number;
}) {
  const nextUser: (number | null)[] = [];
  let after: number | null = null;
  for (let i = blocks.length - 1; i >= 0; i--) {
    nextUser[i] = after;
    const b = blocks[i];
    if ((b.type === "user" && !b.shell) || b.type === "app") if (b.id > 0 && b.delivery !== "failed") after = b.id;
  }
  const menus = threadId !== undefined;
  const lastOfItem = lastBlockOfItem(blocks);
  const lastSwap = lastSwapKey(blocks);
  const threadEngine = useStore((s) => (s.current === null ? undefined : findThread(s.topics, s.current)?.thread.engine));
  const splitAt = (event: number | null) => (event !== null && topic !== null && threadId !== undefined ? { topic, thread: threadId, event } : null);
  const topic = useStore((s) => (s.current === null ? null : (findThread(s.topics, s.current)?.topic.id ?? null)));
  const topicRec = useStore((s) => (s.current === null ? null : (findThread(s.topics, s.current)?.topic ?? null)));
  const areas = useMemo(() => (topicRec ? { folder: topicRec.folder, scratch: topicRec.scratch, home: topicRec.home } : null), [topicRec?.folder, topicRec?.scratch, topicRec?.home]);
  const jumpEvent = useStore((s) => s.jump?.event ?? null);
  const hitKey = jumpEvent === null ? null : blockKeyOf(blocks, jumpEvent);
  useEffect(() => {
    const el = hitKey ? document.querySelector(`[data-key="${hitKey}"]`) : null;
    if (!el) return;
    el.scrollIntoView({ block: "center" });
    // tells the thread at once that it left the bottom, before a re-render sticks it back down
    document.getElementById("thread")?.dispatchEvent(new Event("scroll"));
  }, [hitKey]);
  const hitCls = (key: string) => (key === hitKey ? " jumped" : "");
  const [sel, setSel] = useState<string | null>(null);
  const pick = (key: string) => (e: React.MouseEvent) => {
    if ((e.target as HTMLElement).closest("a,button,summary,input,textarea")) return;
    setSel((cur) => (cur === key ? null : key));
  };
  const selCls = (key: string) => (menus && sel === key ? " sel" : "");
  return (
    <>
      {blocks.map((b, bi) => {
        switch (b.type) {
          case "day":
            return (
              <div className="day" key={b.key}>
                {b.label}
              </div>
            );
          case "user":
            return (
              <div className={`msg user${selCls(b.key)}${hitCls(b.key)}`} key={b.key} data-key={b.key} data-seq={b.seq} onClick={menus ? pick(b.key) : undefined}>
                <div className="urow">
                  {menus && <MsgMenu text={b.text} user={!b.shell} rewindId={b.id > 0 && !b.shell && b.delivery !== "failed" ? b.id : null} split={splitAt(b.id > 0 ? b.id : null)} />}
                  <div className={`bubble${b.shell ? " sh" : ""}`}>
                    {b.shell
                      ? `! ${b.text}`
                      : splitImages(b.text, areas).map((p, i) =>
                          p.kind === "text" ? (
                            p.text
                          ) : (
                            <button
                              key={i}
                              className="imgchip"
                              title={p.path}
                              onClick={(e) => {
                                e.stopPropagation();
                                if (topic !== null) set({ lightbox: { topic, paths: imagePaths(b.text, areas), index: p.index } });
                              }}
                            >
                              Image {p.index + 1}
                            </button>
                          ),
                        )}
                  </div>
                </div>
                {!b.shell && <ImageStrip topic={topic} paths={imagePaths(b.text, areas)} />}
                {b.output && <ShellOut output={b.output} />}
                {b.delivery === "failed" ? (
                  <FailedStamp error={b.error} onRetry={() => threadId !== undefined && retrySend(threadId, b.id)} onEdit={() => threadId !== undefined && editFailed(threadId, b.id)} />
                ) : waiting?.has(b.key) ? (
                  <div className="stamp">queued, sent when the agent finishes</div>
                ) : (
                  b.delivery === "sending" ? <LateStamp label="sending" /> : b.delivery === "queued" ? <LateStamp label="queued" /> : null
                )}
              </div>
            );
          case "app": {
            const open = detail || b.key === hitKey;
            return (
              <div className={`msg fromapp${selCls(b.key)}${hitCls(b.key)}`} key={b.key} data-key={b.key} data-seq={b.seq} onClick={menus ? pick(b.key) : undefined}>
                {menus && <MsgMenu text={b.text} user={false} app rewindId={b.id > 0 && b.delivery !== "failed" ? b.id : null} split={splitAt(b.id > 0 ? b.id : null)} />}
                <details className="sent appmsg" open={open || undefined} key={String(open)}>
                  <summary title={appTooltip(b.from)}>
                    <span className="lead">{b.label.link ? `${b.label.lead} ` : b.label.lead}</span>
                    {b.label.link && (
                      <LinkBtn
                        className="applink"
                        title="Open that conversation"
                        onClick={(e) => {
                          e.preventDefault();
                          e.stopPropagation();
                          void openThread(b.label.link!.thread);
                        }}
                      >
                        {b.label.link.text}
                      </LinkBtn>
                    )}
                  </summary>
                  <div className="appbody">
                    <Md source={b.text} />
                  </div>
                </details>
                {b.delivery === "failed" ? (
                  <FailedStamp error={b.error} onRetry={() => threadId !== undefined && retrySend(threadId, b.id)} />
                ) : b.delivery === "sending" ? (
                  <LateStamp label="sending" />
                ) : b.delivery === "queued" ? (
                  <LateStamp label="queued" />
                ) : null}
              </div>
            );
          }
          case "agent":
            return (
              <div className={`msg agent${selCls(b.key)}${hitCls(b.key)}`} key={b.key} data-key={b.key} onClick={menus ? pick(b.key) : undefined}>
                {menus && (
                  <MsgMenu
                    text={b.parts.flatMap((p) => (p.kind === "text" ? [p.text] : [])).join("\n\n")}
                    user={false}
                    rewindId={nextUser[bi]}
                    split={splitAt(eventIdOfKey(b.key))}
                  />
                )}
                {b.parts.map((p, i) =>
                  p.kind === "text" ? <Md key={i} source={p.text} /> : <ToolsBlock key={i} tools={p.tools} detail={detail} />,
                )}
                <ImageStrip topic={topic} paths={imagePaths(b.parts.flatMap((p) => (p.kind === "text" ? [p.text] : [])).join("\n"), areas)} />
              </div>
            );
          case "shell":
            return (
              <div className="msg user" key={b.key}>
                <ShellOut output={b.output} />
              </div>
            );
          case "answer":
            return (
              <details className="sent" key={b.key} open={detail || undefined}>
                <summary title="Sent by the Nier app with your answers">
                  <span className="lead">{answersSummary(b.answers)}</span>
                </summary>
                <div className="answers">
                  {b.answers.map((a) => (
                    <div className="chip answer" key={a.id} title={a.question ?? undefined}>
                      <span className="okc">{"\u2713"}</span>
                      {a.question && <span className="q">{a.question}</span>}
                      <b>{a.answer}</b>
                      <span className="age">sent</span>
                    </div>
                  ))}
                </div>
              </details>
            );
          case "chip":
            return (
              <div className="chip" key={b.key}>
                {b.text} {b.link && <a href="#">{b.link}</a>}
              </div>
            );
          case "results":
            return (
              <Fragment key={b.key}>
                <details className="sent" open={detail || undefined}>
                  <summary>
                    <span className="lead">{resultsSummary(b.items.length)}</span>
                  </summary>
                  <ul>
                    {b.items.map((i) => (
                      <li key={i.id}>{i.line}</li>
                    ))}
                  </ul>
                </details>
                {b.items
                  .filter((i) => i.script_failed && lastOfItem.get(i.id) === b.key)
                  .map((i) => (
                    <div className="fl" data-fid={i.id} key={i.id}>
                      <div className="fh bad">
                        <span className="bad">{"\u2715"}</span> {i.line}
                      </div>
                      <RunAgain id={i.id} sudo={!!i.sudo} />
                    </div>
                  ))}
              </Fragment>
            );
          case "system":
            return (
              <div className="sysline state" key={b.key}>
                {b.text}
              </div>
            );
          case "marker":
            if (b.kind === "swap") return <SwapMarker key={b.key} block={b} thread={threadId !== undefined && b.key === lastSwap ? threadId : null} engine={threadEngine} />;
            return (
              <div className="marker" data-kind={b.kind} key={b.key}>
                <span>{b.text}</span>
              </div>
            );
          case "flow":
            return <FlowBlock key={b.key} block={b} again={lastOfItem.get(b.itemId) === b.key} />;
        }
      })}
    </>
  );
});
