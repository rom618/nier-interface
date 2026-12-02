import { diffOf } from "../logic/diff";
import type { ToolInput } from "../api/types";

export function DiffView({ tool }: { tool: ToolInput }) {
  const d = diffOf(tool);
  if (!d) return null;
  return (
    <div className="diffv" data-testid="diff">
      <div className="diffp">{d.path}</div>
      <pre className="diffb">
        {d.lines.map((l, i) => (
          <div key={i} className={`dl ${l.kind}`}>
            <span className="dm">{l.kind === "add" ? "+" : l.kind === "del" ? "-" : " "}</span>
            {l.text || " "}
          </div>
        ))}
      </pre>
    </div>
  );
}
