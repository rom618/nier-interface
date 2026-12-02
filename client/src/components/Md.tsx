import type { ReactNode } from "react";
import { type Token, type Tokens, parseMarkdown, safeHref } from "../logic/markdown";

function inline(tokens: Token[] | undefined, prefix: string): ReactNode[] {
  return (tokens ?? []).map((t, i) => {
    const key = `${prefix}.${i}`;
    switch (t.type) {
      case "strong":
        return <strong key={key}>{inline((t as Tokens.Strong).tokens, key)}</strong>;
      case "em":
        return <em key={key}>{inline((t as Tokens.Em).tokens, key)}</em>;
      case "del":
        return <del key={key}>{inline((t as Tokens.Del).tokens, key)}</del>;
      case "codespan":
        return <code key={key}>{(t as Tokens.Codespan).text}</code>;
      case "br":
        return <br key={key} />;
      case "link": {
        const l = t as Tokens.Link;
        const href = safeHref(l.href);
        return href ? (
          <a key={key} href={href} target="_blank" rel="noreferrer noopener">
            {inline(l.tokens, key)}
          </a>
        ) : (
          <span key={key}>{inline(l.tokens, key)}</span>
        );
      }
      case "image":
        return <span key={key}>{(t as Tokens.Image).text}</span>;
      case "escape":
      case "text": {
        const x = t as Tokens.Text;
        return x.tokens?.length ? <span key={key}>{inline(x.tokens, key)}</span> : x.text;
      }
      default:
        return (t as { raw?: string }).raw ?? "";
    }
  });
}

function blocks(tokens: Token[], prefix: string): ReactNode[] {
  const out: ReactNode[] = [];
  tokens.forEach((t, i) => {
    const key = `${prefix}.${i}`;
    switch (t.type) {
      case "space":
        return;
      case "heading": {
        const h = t as Tokens.Heading;
        const Tag = (h.depth <= 1 ? "h2" : "h3") as "h2" | "h3";
        out.push(<Tag key={key}>{inline(h.tokens, key)}</Tag>);
        return;
      }
      case "paragraph":
        out.push(<p key={key}>{inline((t as Tokens.Paragraph).tokens, key)}</p>);
        return;
      case "text": {
        const x = t as Tokens.Text;
        out.push(<p key={key}>{x.tokens?.length ? inline(x.tokens, key) : x.text}</p>);
        return;
      }
      case "code":
        out.push(<pre key={key}>{(t as Tokens.Code).text}</pre>);
        return;
      case "blockquote":
        out.push(<blockquote key={key}>{blocks((t as Tokens.Blockquote).tokens, key)}</blockquote>);
        return;
      case "hr":
        out.push(<hr key={key} />);
        return;
      case "list": {
        const l = t as Tokens.List;
        const items = l.items.map((it, j) => <li key={`${key}.${j}`}>{blocks(it.tokens, `${key}.${j}`)}</li>);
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
                      {inline(c.tokens, `${key}.h${j}`)}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {tb.rows.map((r, j) => (
                  <tr key={j}>
                    {r.map((c, k) => (
                      <td key={k} style={{ textAlign: c.align ?? undefined }}>
                        {inline(c.tokens, `${key}.${j}.${k}`)}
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

export function Md({ source }: { source: string }) {
  return <div className="md">{blocks(parseMarkdown(source), "m")}</div>;
}
