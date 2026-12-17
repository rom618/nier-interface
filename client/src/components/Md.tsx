import { Fragment, memo, type ReactNode } from "react";
import { type Areas, type MathSpan, type Seg, type Token, type Tokens, parseWithMath, requestOpenFile, safeHref, splitText, topicPath } from "../logic/markdown";
import { findThread } from "../logic/threads";
import { getState } from "../store/store";
import { openItemRef, showSide } from "../store/actions";
import { CodeBlock } from "./CodeBlock";
import { Diagram, Tex } from "./Diagram";
import "../md.css";

export type PageLink = (href: string) => (() => void) | null;

interface Ctx {
  areas: Areas | null;
  math: MathSpan[];
  link?: PageLink;
  linked?: boolean;
}

function currentAreas(): Areas | null {
  const s = getState();
  if (s.current === null) return null;
  const t = findThread(s.topics, s.current)?.topic;
  return t ? { folder: t.folder, scratch: t.scratch, home: t.home } : null;
}

function FileLink({ path, text }: { path: string; text: string }) {
  return (
    <button type="button" className="mdfile" data-path={path} title={`Open ${path}`} onClick={() => requestOpenFile(path, () => showSide("files"))}>
      {text}
    </button>
  );
}

function segs(list: Seg[], key: string, ctx: Ctx): ReactNode[] {
  return list.map((g, i) => {
    const k = `${key}.s${i}`;
    switch (g.kind) {
      case "text":
        return g.text;
      case "file":
        return <FileLink key={k} path={g.path} text={g.text} />;
      case "issue":
        return (
          <a key={k} href={g.href} target="_blank" rel="noreferrer noopener">
            {g.text}
          </a>
        );
      case "item":
        return ctx.linked ? (
          g.text
        ) : (
          <button key={k} type="button" className="mditem" data-item={g.id} title={`Open item #${g.id}`} onClick={() => void openItemRef(g.id)}>
            {g.text}
          </button>
        );
      case "math": {
        const m = ctx.math[g.index];
        return m ? <Tex key={k} tex={m.tex} display={m.display} /> : "";
      }
    }
  });
}

function inline(tokens: Token[] | undefined, prefix: string, ctx: Ctx): ReactNode[] {
  return (tokens ?? []).map((t, i) => {
    const key = `${prefix}.${i}`;
    switch (t.type) {
      case "strong":
        return <strong key={key}>{inline((t as Tokens.Strong).tokens, key, ctx)}</strong>;
      case "em":
        return <em key={key}>{inline((t as Tokens.Em).tokens, key, ctx)}</em>;
      case "del":
        return <del key={key}>{inline((t as Tokens.Del).tokens, key, ctx)}</del>;
      case "codespan": {
        const text = (t as Tokens.Codespan).text;
        const p = topicPath(text, ctx.areas);
        return p ? (
          <code key={key}>
            <FileLink path={p} text={text} />
          </code>
        ) : (
          <code key={key}>{text}</code>
        );
      }
      case "br":
        return <br key={key} />;
      case "link": {
        const l = t as Tokens.Link;
        const go = ctx.link?.(l.href);
        if (go)
          return (
            <a
              key={key}
              href={l.href}
              className="mdpage"
              onClick={(e) => {
                e.preventDefault();
                go();
              }}
            >
              {inline(l.tokens, key, { ...ctx, linked: true })}
            </a>
          );
        const href = safeHref(l.href);
        const inner = inline(l.tokens, key, { ...ctx, linked: true });
        return href ? (
          <a key={key} href={href} target="_blank" rel="noreferrer noopener">
            {inner}
          </a>
        ) : (
          <span key={key}>{inner}</span>
        );
      }
      case "image":
        return <span key={key}>{(t as Tokens.Image).text}</span>;
      case "escape":
      case "text": {
        const x = t as Tokens.Text;
        return x.tokens?.length ? <span key={key}>{inline(x.tokens, key, ctx)}</span> : <Fragment key={key}>{segs(splitText(x.text, ctx.areas), key, ctx)}</Fragment>;
      }
      default:
        return (t as { raw?: string }).raw ?? "";
    }
  });
}

function blocks(tokens: Token[], prefix: string, ctx: Ctx): ReactNode[] {
  const out: ReactNode[] = [];
  tokens.forEach((t, i) => {
    const key = `${prefix}.${i}`;
    switch (t.type) {
      case "space":
        return;
      case "heading": {
        const h = t as Tokens.Heading;
        const Tag = (h.depth <= 1 ? "h2" : "h3") as "h2" | "h3";
        out.push(<Tag key={key}>{inline(h.tokens, key, ctx)}</Tag>);
        return;
      }
      case "paragraph":
        out.push(<p key={key}>{inline((t as Tokens.Paragraph).tokens, key, ctx)}</p>);
        return;
      case "text": {
        const x = t as Tokens.Text;
        out.push(<p key={key}>{x.tokens?.length ? inline(x.tokens, key, ctx) : segs(splitText(x.text, ctx.areas), key, ctx)}</p>);
        return;
      }
      case "code": {
        const c = t as Tokens.Code;
        const lang = (c.lang ?? "").trim().split(/\s+/)[0].toLowerCase();
        if (lang === "mermaid") out.push(<Diagram key={key} source={c.text} />);
        else if (lang === "svg") out.push(<img key={key} className="mdsvg" alt="svg" src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(c.text)}`} />);
        else out.push(<CodeBlock key={key} code={c.text} lang={lang} />);
        return;
      }
      case "blockquote":
        out.push(<blockquote key={key}>{blocks((t as Tokens.Blockquote).tokens, key, ctx)}</blockquote>);
        return;
      case "hr":
        out.push(<hr key={key} />);
        return;
      case "list": {
        const l = t as Tokens.List;
        const items = l.items.map((it, j) => <li key={`${key}.${j}`}>{blocks(it.tokens, `${key}.${j}`, ctx)}</li>);
        out.push(l.ordered ? <ol key={key} start={typeof l.start === "number" ? l.start : undefined}>{items}</ol> : <ul key={key}>{items}</ul>);
        return;
      }
      case "table": {
        const tb = t as Tokens.Table;
        out.push(
          <div className="mdt" key={key}>
            <table>
              <thead>
                <tr>
                  {tb.header.map((c, j) => (
                    <th key={j} style={{ textAlign: c.align ?? undefined }}>
                      {inline(c.tokens, `${key}.h${j}`, ctx)}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {tb.rows.map((r, j) => (
                  <tr key={j}>
                    {r.map((c, k) => (
                      <td key={k} style={{ textAlign: c.align ?? undefined }}>
                        {inline(c.tokens, `${key}.${j}.${k}`, ctx)}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>,
        );
        return;
      }
      default:
        out.push(<p key={key}>{(t as { raw?: string }).raw ?? ""}</p>);
    }
  });
  return out;
}

const parsed = new Map<string, ReturnType<typeof parseWithMath>>();

function parseCached(source: string) {
  let p = parsed.get(source);
  if (p) parsed.delete(source);
  else p = parseWithMath(source);
  parsed.set(source, p);
  if (parsed.size > 600) parsed.delete(parsed.keys().next().value as string);
  return p;
}

export const Md = memo(function Md({ source, link }: { source: string; link?: PageLink }) {
  const p = parseCached(source);
  return <div className="md">{blocks(p.tokens, "m", { areas: currentAreas(), math: p.math, link })}</div>;
});
