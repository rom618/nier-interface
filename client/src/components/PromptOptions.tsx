import type { Item } from "../api/types";
import { type FormState, answerText, choicesOf, cursorOf, isAnswered, isPicked } from "../logic/promptForm";
import { denyPrompt, promptSelect, promptSubmit, promptTab } from "../store/actions";
import { scriptLabel } from "../logic/topics";

export const ownsField = (item: Item): boolean => (!!item.form || item.kind === "question") && choicesOf(item).some((c) => c.free);

export function OptionList({ item, form }: { item: Item; form: FormState }) {
  const own = ownsField(item);
  return (
    <div className="opts" role={item.form?.multi ? "group" : "radiogroup"}>
      {choicesOf(item).map((c, i) => {
        if (c.next || (own && c.free)) return null;
        const on = isPicked(item, form, i);
        const kb = cursorOf(form, item) === i;
        return (
          <button
            key={c.label}
            className={`opt${on ? " on" : ""}${kb ? " cur" : ""}${c.desc ? " hasd" : ""}`}
            role={item.form?.multi ? "checkbox" : "radio"}
            aria-checked={on}
            onClick={() => promptSelect(i)}
          >
            <span className="optn" aria-hidden="true">{i + 1}</span>
            <span className="optt">
              <span className="optl">{c.label}</span>
              {c.desc && <span className="optd">{c.desc}</span>}
            </span>
            <i className={item.form?.multi ? "cb" : "rb"} aria-hidden="true" />
          </button>
        );
      })}
    </div>
  );
}

export function NextRow({ item, form }: { item: Item; form: FormState }) {
  const i = choicesOf(item).findIndex((c) => c.next);
  if (i < 0) return null;
  return (
    <button className={`opt nextrow${cursorOf(form, item) === i ? " cur" : ""}`} data-act="next" onClick={() => promptSelect(i)}>
      <span className="optn" aria-hidden="true">{i + 1}</span>
      <span className="optt">
        <span className="optl">{choicesOf(item)[i].label}</span>
      </span>
    </button>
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
      <div className="opts rvacts">
        <button className="opt" data-act="review-submit" onClick={promptSubmit}>
          <span className="optn" aria-hidden="true">1</span>
          <span className="optl">Submit answers</span>
        </button>
        <button className="opt" data-act="review-cancel" onClick={() => denyPrompt(true)}>
          <span className="optn" aria-hidden="true">2</span>
          <span className="optl">Cancel</span>
        </button>
      </div>
    </div>
  );
}

export function previewOf(item: Item | null, form: FormState): string | undefined {
  if (!item?.form || item.form.multi) return undefined;
  const cs = choicesOf(item);
  if (!cs.some((c) => c.preview)) return undefined;
  return cs[cursorOf(form, item)]?.preview ?? "";
}
