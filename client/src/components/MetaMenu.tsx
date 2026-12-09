import { chooseModelEffort, runNierCommand, setModal, toggleMeta } from "../store/actions";
import { useCaps, useCurrent } from "../store/selectors";
import { metaShown } from "../logic/engines";
import { useStore } from "../store/store";
import { tok } from "../logic/format";
import { cacheLine, chipView, modelLabel, modelMatches, pctLevel } from "../logic/meta";
import { Btn, Chip, Modal, useNow } from "./Primitives";

export function MetaChip() {
  const cur = useCurrent();
  const meta = useStore((s) => (s.current === null ? undefined : s.meta[s.current]));
  const caps = useCaps();
  const view = chipView(meta, cur?.thread.model_effective ?? cur?.thread.model, cur?.thread.effort_effective ?? cur?.thread.effort);
  if (!cur || !view || !metaShown(caps)) return null;
  const level = view.pct === null ? "ok" : pctLevel(view.pct);
  return (
    <button id="metaChip" className={`metachip ${level}`} title="Model, effort, context (Alt P)" aria-label={`${view.model}, ${view.effort} effort${view.pct !== null ? `, context ${view.pct}%` : ""}`} onClick={toggleMeta}>
      <span className="mm">{view.model}</span>
      {view.effort && <span className="me">{view.effort}</span>}
      {view.pct !== null && (
        <span className="mctx" aria-hidden="true">
          <span className={`ub${level === "high" ? " warn" : ""}`}>
            <i style={{ width: `${Math.min(100, view.pct)}%` }} />
          </span>
          <span className="mp">{view.pct}%</span>
        </span>
      )}
    </button>
  );
}

export function MetaMenu() {
  const cur = useCurrent();
  const meta = useStore((s) => (s.current === null ? undefined : s.meta[s.current]));
  const note = useStore((s) => (s.current === null ? "" : (s.metaApplies[s.current] ?? "")));
  const now = useNow(1000);
  const caps = useCaps();
  const engines = useStore((s) => s.engines);
  if (!cur) return null;
  const thread = cur.thread;
  const engine = engines[thread.engine];
  const models = engine?.models ?? [];
  const main = models.filter((m) => m.group === "main");
  const older = models.filter((m) => m.group !== "main");
  const label = (id: string) => models.find((m) => m.id === id)?.label ?? modelLabel(id);
  const effort = thread.effort ?? thread.effort_effective ?? meta?.effort ?? "";
  const pct = meta ? Math.round(meta.ctx_pct) : 0;
  return (
    <Modal id="meta" className="sheet" onClose={() => setModal(null)}>
      <div className="mbox">
        <div className="metam">
          {caps.has("models") && (
          <>
          <h3>Model ({engine?.label ?? thread.engine})</h3>
          {engine?.models_error && (
            <div className="mnote" title={engine.models_error}>
              Model list unavailable
            </div>
          )}
          <div className="mrad" role="radiogroup" aria-label="Model">
            {[null, ...main].map((m) => (
              <Chip key={m?.id ?? "default"} role="radio" aria-checked={modelMatches(thread.model, m?.id ?? null)} pressed={modelMatches(thread.model, m?.id ?? null)} data-model={m?.id ?? "default"} onClick={() => void chooseModelEffort({ model: m?.id ?? null })}>
                {m === null ? (engine?.default_model ? `Default (${label(engine.default_model)})` : "Default") : m.label}
              </Chip>
            ))}
          </div>
          {(older.length > 0 || (thread.model && !models.some((m) => m.id === thread.model))) && (
            <>
              <h3>Older models</h3>
              <div className="mrad" role="radiogroup" aria-label="Older models">
                {older.map((m) => (
                  <Chip key={m.id} role="radio" aria-checked={modelMatches(thread.model, m.id)} pressed={modelMatches(thread.model, m.id)} data-model={m.id} onClick={() => void chooseModelEffort({ model: m.id })}>
                    {m.label}
                  </Chip>
                ))}
                {thread.model && !models.some((m) => m.id === thread.model) && (
                  <Chip role="radio" aria-checked pressed data-model={thread.model}>
                    {modelLabel(thread.model)}
                  </Chip>
                )}
              </div>
            </>
          )}
          </>
          )}
          {caps.has("effort") && (
          <>
          <h3>Effort</h3>
          <div className="seg" role="radiogroup" aria-label="Effort">
            {(engine?.efforts ?? []).map((x) => (
              <button key={x} type="button" role="radio" aria-checked={effort === x} aria-pressed={effort === x} data-effort={x} onClick={() => void chooseModelEffort({ effort: x })}>
                {x}
              </button>
            ))}
          </div>
          </>
          )}
          {note && <div className="mnote" id="metaNote">{note}</div>}
          {meta && caps.has("statusline") && (
            <>
              <h3>Context</h3>
              <div className={`cbar ${pctLevel(pct)}`} role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
                <i style={{ width: `${Math.min(100, pct)}%` }} />
              </div>
              <div className="mrow">
                <span id="metaCtx">
                  {tok(meta.ctx_used)} / {tok(meta.ctx_size)} tokens, {pct}%
                </span>
                {caps.has("warming") && <span id="metaCache">{cacheLine(meta, now)}</span>}
              </div>
              <div className="mact">
                {caps.has("compact") && (
                  <Btn small onClick={() => { runNierCommand("compact"); setModal(null); }}>
                    Compact
                  </Btn>
                )}
                <Btn small onClick={() => { runNierCommand("clear"); setModal(null); }}>
                  Clear
                </Btn>
              </div>
            </>
          )}
        </div>
      </div>
    </Modal>
  );
}
