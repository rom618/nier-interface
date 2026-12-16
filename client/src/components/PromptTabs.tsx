import type { Item } from "../api/types";
import { isPlan } from "../logic/promptForm";

export const TABN: Record<string, string> = {
  question: "Question",
  permission: "Permission",
  script: "Script",
  check: "Check",
  decision: "Decision",
  later: "Check",
  proposal: "Proposal",
};

export const DROP_AT = 6;
const WORDS = 4;

export function tabLabelsOf(items: Item[]): string[] {
  const names = items.map((t) => (t.form ? t.form.header : isPlan(t) ? "Plan" : TABN[t.kind]));
  return items.map((t, i) => {
    if (!t.form || new Set(names).size === names.length) return names[i];
    const w = t.form.question.trim().split(/\s+/);
    return `${w.slice(0, WORDS).join(" ")}${w.length > WORDS ? "\u2026" : ""}`;
  });
}
