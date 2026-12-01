import { parseInline, parseMarkdown } from "../logic/markdown";

function Inline({ text }: { text: string }) {
  return (
    <>
      {parseInline(text).map((p, i) => (p.t === "code" ? <code key={i}>{p.s}</code> : p.t === "b" ? <b key={i}>{p.s}</b> : p.s))}
    </>
  );
}

export function Md({ source }: { source: string }) {
  return (
    <div className="md">
      {parseMarkdown(source).map((b, i) => {
        if (b.type === "h") return b.level === 1 ? <h2 key={i}><Inline text={b.text} /></h2> : <h3 key={i}><Inline text={b.text} /></h3>;
        if (b.type === "ul")
          return (
            <ul key={i}>
              {b.items.map((x, j) => (
                <li key={j}>
                  <Inline text={x} />
                </li>
              ))}
            </ul>
          );
        if (b.type === "code") return <pre key={i}>{b.text}</pre>;
        return (
          <p key={i}>
            <Inline text={b.text} />
          </p>
        );
      })}
    </div>
  );
}
