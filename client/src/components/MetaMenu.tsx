import { chooseModelEffort, runNierCommand, setModal, toggleMeta } from "../store/actions";
import { useCaps, useCurrent } from "../store/selectors";
import { metaShown } from "../logic/engines";
import { useStore } from "../store/store";
import { tok } from "../logic/format";
import { EFFORTS, MODELS, OLDER_MODELS, cacheLine, chipView, modelLabel, modelMatches, pctLevel } from "../logic/meta";
import { Btn, Chip, Modal, useNow } from "./Primitives";

export function MetaChip() {
  const cur = useCurrent();
  const meta = useStore((s) => (s.current === null ? undefined : s.meta[s.current]));
  const caps = useCaps();
  const view = chipView(meta, cur?.topic.model_effective ?? cur?.topic.model, cur?.topic.effort_effective ?? cur?.topic.effort);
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
  if (!cur) return null;
  const topic = cur.topic;
  const effort = topic.effort ?? topic.effort_effective ?? meta?.effort ?? "";
  const pct = meta ? Math.round(meta.ctx_pct) : 0;
  return (
    <Modal id="meta" className="sheet" onClose={() => setModal(null)}>
      <div className="mbox">
        <div className="metam">
          {caps.has("models") && (
          <>
          <h3>Model</h3>
          <div className="mrad" role="radiogroup" aria-label="Model">
            {[null, ...MODELS].map((m) => (
              <Chip key={m ?? "default"} role="radio" aria-checked={modelMatches(topic.model, m)} pressed={modelMatches(topic.model, m)} data-model={m ?? "default"} onClick={() => void chooseModelEffort({ model: m })}>
                {m === null ? `Default (${modelLabel(topic.model_effective && !topic.model ? topic.model_effective : "opus")})` : modelLabel(m)}
              </Chip>
            ))}
          </div>
          <h3>Older models</h3>
          <div className="mrad" role="radiogroup" aria-label="Older models">
            {OLDER_MODELS.map((m) => (
              <Chip key={m} role="radio" aria-checked={modelMatches(topic.model, m)} pressed={modelMatches(topic.model, m)} data-model={m} onClick={() => void chooseModelEffort({ model: m })}>
                {modelLabel(m)}
              </Chip>
            ))}
            {topic.model && !MODELS.includes(topic.model) && !OLDER_MODELS.includes(topic.model) && (
              <Chip role="radio" aria-checked pressed data-model={topic.model}>
                {modelLabel(topic.model)}
              </Chip>
            )}
          </div>
          </>
          )}
          {caps.has("effort") && (
          <>
          <h3>Effort</h3>
          <div className="seg" role="radiogroup" aria-label="Effort">
            {EFFORTS.map((x) => (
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
