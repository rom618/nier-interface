import { useEffect, useMemo, useRef } from "react";
import { engineAtDigit, pickable, stepEngine } from "../logic/engines";
import { useStore } from "../store/store";

export function EnginePick({ value, onChange, onSubmit, autoFocus = false }: { value: string; onChange: (engine: string) => void; onSubmit?: () => void; autoFocus?: boolean }) {
  const engines = useStore((s) => s.engines);
  const list = useMemo(() => pickable(engines), [engines]);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (autoFocus) ref.current?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus();
  }, [autoFocus]);
  const move = (engine: string) => {
    onChange(engine);
    requestAnimationFrame(() => ref.current?.querySelector<HTMLElement>(`[data-engine="${engine}"]`)?.focus());
  };
  return (
    <div
      ref={ref}
      className="enginepick"
      id="enginePick"
      role="radiogroup"
      aria-label="Engine"
      onKeyDown={(e) => {
        const stop = () => {
          e.preventDefault();
          e.stopPropagation();
        };
        if (e.key === "ArrowRight" || e.key === "ArrowDown") {
          stop();
          move(stepEngine(list, value, 1));
        } else if (e.key === "ArrowLeft" || e.key === "ArrowUp") {
          stop();
          move(stepEngine(list, value, -1));
        } else if (/^[1-9]$/.test(e.key) && !e.ctrlKey && !e.altKey && !e.metaKey) {
          stop();
          const pick = engineAtDigit(list, e.key);
          if (pick) move(pick);
        } else if (e.key === "Enter" && onSubmit) {
          stop();
          onSubmit();
        }
      }}
    >
      {list.map((p, i) => (
        <button
          key={p.name}
          type="button"
          className="chip2"
          role="radio"
          aria-checked={value === p.name}
          aria-disabled={p.disabled || undefined}
          data-engine={p.name}
          tabIndex={value === p.name ? 0 : -1}
          title={p.disabled ? p.reason : undefined}
          onClick={() => !p.disabled && onChange(p.name)}
        >
          <span className="epk">{i + 1}</span>
          {p.label}
          {p.auto && <span className="tag">Auto</span>}
        </button>
      ))}
    </div>
  );
}
