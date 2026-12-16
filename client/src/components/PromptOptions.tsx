import type { Item } from "../api/types";
import { type FormState, answerText, choicesOf, cursorOf, isAnswered, isPicked } from "../logic/promptForm";
import { promptSelect, promptTab } from "../store/actions";
import { scriptLabel } from "../logic/topics";

export function OptionList({ item, form }: { item: Item; form: FormState }) {
  return (
    <div className="opts" role={item.form?.multi ? "group" : "radiogroup"}>
      {choicesOf(item).map((c, i) => {
        const on = isPicked(item, form, i);
        const kb = cursorOf(form, item) === i;
        if (c.next)
          return (
            <button key="next" className={`opt${kb ? " cur" : ""}`} data-act="next" onClick={() => promptSelect(i)}>
              <span className="optt">
                <span className="optl">
                  <span className="optn">{i + 1}.</span>
                  {c.label}
                </span>
              </span>
            </button>
          );
        return (
          <button
            key={c.label}
            className={`opt${on ? " on" : ""}${kb ? " cur" : ""}${c.desc ? " hasd" : ""}`}
            role={item.form?.multi ? "checkbox" : "radio"}
            aria-checked={on}
            onClick={() => promptSelect(i)}
          >
            <i className={item.form?.multi ? "cb" : "rd"} />
            <span className="optt">
              <span className="optl">
                {item.form ? <span className="optn">{i + 1}.</span> : null}
                {c.label}
              </span>
              {c.desc && <span className="optd">{c.desc}</span>}
            </span>
          </button>
        );
      })}
    </div>
  );
}

export function ReviewList({ items, form }: { items: Item[]; form: FormState }) {
  return (
    <div className="rvl">
      {items.map((t, i) => {
        const a = t.kind === "script" ? (t.run ? "running" : "not run yet") : isAnswered(t, form) ? answerText(t, form) : "not answered";
        return (
          <button key={t.id} className={`rvr${form.rcur === i ? " cur" : ""}`} onClick={() => promptTab(i)}>
            <span className="rvq">{t.kind === "script" ? scriptLabel(t).name || t.text : t.text}</span>
            <span className={`rva${a === "not answered" || a === "not run yet" ? " none" : ""}`}>{a}</span>
          </button>
        );
      })}
    </div>
  );
}

export function previewOf(item: Item | null, form: FormState): string | undefined {
  if (!item?.form || item.form.multi) return undefined;
  const cs = choicesOf(item);
  if (!cs.some((c) => c.preview)) return undefined;
  return cs[cursorOf(form, item)]?.preview ?? "";
}
