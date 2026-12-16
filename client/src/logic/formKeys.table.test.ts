import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Item, Thread, Topic } from "../api/types";
import { choicesOf, cursorOf, formId, type FormState } from "./promptForm";

const { answerItem } = vi.hoisted(() => ({ answerItem: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), answerItem }));

const store = await import("../store/store");
const { promptKey } = await import("../keyboard");
const { blockersOf } = await import("../store/selectors");

interface Row {
  action: string;
  label?: string;
}

const table = JSON.parse(readFileSync(join(dirname(fileURLToPath(import.meta.url)), "../../../crates/nier/tests/fixtures/forms/keys.json"), "utf8")) as { contexts: Record<string, Record<string, Row>> };

export const KNOWN_GAPS: Record<string, string> = {};

const TOPIC = 1;
const COLOR = { question: "Which color?", header: "Color", options: [{ label: "Red" }, { label: "Blue" }] };
const FRUIT = { question: "Which fruits?", header: "Fruit", multiSelect: true, options: [{ label: "Apple" }, { label: "Pear" }, { label: "Plum" }] };

const base = { topic_id: TOPIC, thread_id: 1, blocking: true, created: 1, text: "x", short: "x" };
const formItem = (id: number, questions: unknown[]) => ({ ...base, id, kind: "question", choices: [], allow_other: true, questions }) as unknown as Item;
const permItem = (id: number, tool: string) =>
  ({
    ...base,
    id,
    kind: "permission",
    cmd: "mkdir x",
    tool: { name: tool, input: {} },
    choices:
      tool === "ExitPlanMode"
        ? [
            { id: "accept_edits", label: "Yes, and use auto mode" },
            { id: "manual", label: "Yes, manually approve edits" },
            { id: "keep_planning", label: "Tell Claude what to change" },
          ]
        : [
            { id: "allow", label: "Allow" },
            { id: "allow_always", label: "Allow always: edits in /work/topic for this session" },
            { id: "deny", label: "Deny" },
          ],
  }) as unknown as Item;

const thread = { id: 1, topic_id: TOPIC, parent_thread_id: null, title: "t", base: "active", state: "idle", last_line: "", depth: 0, archived: false, last_activity: 1, engine: "claude-code" } as unknown as Thread;
const topic = { id: TOPIC, name: "t", state: "active", goal: "", threads: [thread] } as unknown as Topic;

let focused = "";

interface World {
  items: Item[];
  form: FormState;
  field?: { value: string };
}

const fid = (parent: number, index: number) => formId(parent, index);

function world(context: string, action: string, key: string): World {
  const down = action === "move:down";
  const up = action === "move:up";
  const cur = up ? 1 : 0;
  const answers = (id: number, a: object) => ({ [id]: a });
  switch (context) {
    case "question.single":
      return { items: [formItem(10, [COLOR])], form: { idx: 0, answers: cur ? answers(fid(10, 0), { cur }) : {} } };
    case "question.other_field":
      return { items: [formItem(10, [COLOR])], form: { idx: 0, answers: answers(fid(10, 0), { sel: 2, cur: 2, free: "x" }) }, field: { value: "x" } };
    case "question.tabs":
      return { items: [formItem(10, [COLOR, FRUIT])], form: { idx: action === "prev_tab" ? 1 : 0, answers: cur ? answers(fid(10, 0), { cur }) : {} } };
    case "question.multi":
      return { items: [formItem(10, [COLOR, FRUIT])], form: { idx: 1, answers: { ...answers(fid(10, 0), { sel: 0 }), ...(down || up ? answers(fid(10, 1), { cur: up ? 1 : 0 }) : {}) } } };
    case "question.multi_next":
      return { items: [formItem(10, [COLOR, FRUIT])], form: { idx: 1, answers: { ...answers(fid(10, 0), { sel: 0 }), ...answers(fid(10, 1), { multi: [0], sel: 0, cur: 4 }) } } };
    case "question.review":
      return { items: [formItem(10, [COLOR, FRUIT])], form: { idx: 2, answers: { ...answers(fid(10, 0), { sel: 0 }), ...answers(fid(10, 1), { multi: [0], sel: 0 }) }, rcur: up ? 1 : undefined } };
    case "permission":
      return { items: [permItem(20, "Bash")], form: { idx: 0, answers: cur ? answers(20, { cur }) : {} } };
    case "plan":
      return { items: [permItem(20, "ExitPlanMode")], form: { idx: 0, answers: cur ? answers(20, { cur }) : {} } };
  }
  throw new Error(`no world for ${context} ${key}`);
}

function keyEvent(key: string, field?: { value: string }): { event: KeyboardEvent; taken: () => boolean } {
  let taken = false;
  const target = field
    ? { tagName: "TEXTAREA", value: field.value, selectionStart: field.value.length, selectionEnd: field.value.length, classList: { contains: () => false } }
    : { tagName: "DIV", classList: { contains: () => false } };
  const shift = key === "Shift+Tab";
  const event = { key: shift ? "Tab" : key, shiftKey: shift, ctrlKey: false, metaKey: false, altKey: false, target, preventDefault: () => (taken = true) } as unknown as KeyboardEvent;
  return { event, taken: () => taken };
}

type Seen = { sent: { id: number; body: any }[]; before: FormState; after: FormState; items: Item[]; taken: boolean; current: Item | undefined };

async function play(w: World, key: string): Promise<Seen> {
  store.set({ topics: [topic], current: 1, items: w.items, sending: {}, forms: { [TOPIC]: w.form }, workers: {}, turn: {} });
  const before = store.getState().forms[TOPIC];
  const { event, taken } = keyEvent(key, w.field);
  const took = promptKey(event);
  await new Promise((r) => setTimeout(r, 5));
  const list = blockersOf(store.getState(), TOPIC);
  return {
    sent: answerItem.mock.calls.map(([id, body]) => ({ id, body })),
    before,
    after: store.getState().forms[TOPIC] ?? before,
    items: list,
    taken: took && taken(),
    current: list[before.idx],
  };
}

const labelClass = (label: string): string => {
  if (/^(yes|allow)$/i.test(label)) return "yes";
  if (/always allow|don.t ask again|allow always/i.test(label)) return "always";
  if (/^(no|deny)$/i.test(label)) return "no";
  if (/auto mode/i.test(label)) return "yes_auto";
  if (/manually approve/i.test(label)) return "yes_manual";
  return label;
};

const choiceClass = (id: string): string => ({ allow: "yes", allow_always: "always", deny: "no", accept_edits: "yes_auto", manual: "yes_manual", keep_planning: "no" })[id] ?? id;

function moved(seen: Seen, dir: 1 | -1): string | null {
  if (seen.sent.length) return "it answered instead of moving";
  if (seen.after.rcur !== seen.before.rcur) return null;
  const item = seen.current;
  if (!item) return "no current item";
  const len = choicesOf(item).length + (item.form && !item.form.multi ? 1 : 0);
  const from = cursorOf(seen.before, item);
  const to = cursorOf(seen.after, item);
  return to === (from + (dir === 1 ? 1 : len - 1)) % len ? null : `cursor ${from} -> ${to}`;
}

export async function follows(context: string, key: string, row: Row): Promise<string | null> {
  const [kind, arg] = row.action.split(":");
  const w = world(context, row.action, key);
  answerItem.mockReset().mockResolvedValue({ id: 0, closed: { line: "", fail: false, blocking: true, log: [] } });
  focused = "";
  const seen = await play(w, key);
  const sentOne = (): string | null => (seen.sent.length === 1 ? null : `${seen.sent.length} answers sent`);
  switch (kind) {
    case "move":
      return seen.taken ? moved(seen, arg === "down" ? 1 : -1) : "the key is not handled";
    case "none": {
      if (seen.sent.length) return "it answered";
      const same = JSON.stringify(seen.before) === JSON.stringify(seen.after);
      return same ? null : "it changed the form";
    }
    case "type_other": {
      if (context === "question.other_field") return !seen.taken && !seen.sent.length ? null : "the key is not left to the Other field";
      const typed = seen.current ? (seen.after.answers[seen.current.id]?.free ?? "") : "";
      return seen.taken && typed.endsWith(key) ? null : "the key is not typed into the Other field";
    }
    case "amend":
      return seen.taken && focused.includes("pcom") && !seen.sent.length ? null : "the key does not open the comment field";
    case "toggle": {
      const item = seen.current!;
      const index = /^\d$/.test(key) ? Number(key) - 1 : cursorOf(seen.before, item);
      const was = seen.before.answers[item.id]?.multi ?? [];
      const now = seen.after.answers[item.id]?.multi ?? [];
      return was.includes(index) !== now.includes(index) && !seen.sent.length ? null : `option ${index + 1} did not toggle`;
    }
    case "next_tab":
      return seen.after.idx === seen.before.idx + 1 && !seen.sent.length ? null : `tab ${seen.before.idx} -> ${seen.after.idx}`;
    case "prev_tab":
      return seen.after.idx === seen.before.idx - 1 && !seen.sent.length ? null : `tab ${seen.before.idx} -> ${seen.after.idx}`;
    case "cancel": {
      if (sentOne()) return sentOne();
      const body = seen.sent[0].body;
      return body.choice === "deny" || body.choice === "keep_planning" || (body.answers && Object.keys(body.answers).length === 0) ? null : `sent ${JSON.stringify(body)}`;
    }
    case "submit":
      return sentOne();
    case "allow_always":
      return sentOne() ?? (seen.sent[0].body.choice === "allow_always" ? null : `sent ${JSON.stringify(seen.sent[0].body)}`);
    case "pick": {
      const n = Number(arg);
      if (context === "question.review") {
        if (sentOne()) return sentOne();
        const body = seen.sent[0].body;
        const cancel = body.answers && Object.keys(body.answers).length === 0;
        return /cancel/i.test(row.label ?? "") === !!cancel ? null : `row ${n} (${row.label}) is not answered the same way`;
      }
      if (context === "question.tabs") {
        const sel = seen.after.answers[seen.current!.id]?.sel;
        return sel === n - 1 && seen.after.idx === seen.before.idx + 1 ? null : `option ${n} not picked and the next tab not opened`;
      }
      if (context === "question.single") {
        if (sentOne()) return sentOne();
        const answers = seen.sent[0].body.answers ?? {};
        return Object.values(answers).includes(row.label) ? null : `sent ${JSON.stringify(seen.sent[0].body)}`;
      }
      if (sentOne()) return seen.sent.length ? sentOne() : `there is no option ${n}`;
      return choiceClass(seen.sent[0].body.choice) === labelClass(row.label ?? "") ? null : `option ${n} is "${row.label}" in Claude Code, Nier sent ${seen.sent[0].body.choice}`;
    }
  }
  return `unknown action ${row.action}`;
}

const rows = Object.entries(table.contexts).flatMap(([context, keys]) => Object.entries(keys).map(([key, row]) => ({ id: `${context} ${JSON.stringify(key)} ${row.action}`, context, key, row })));

beforeEach(() => {
  (globalThis as { document?: unknown }).document = { getElementById: () => null, querySelector: (sel: string) => ({ focus: () => (focused = sel) }) };
});

describe("Claude Code's key table against promptKey", () => {
  it("has rows for every context", () => {
    expect(Object.keys(table.contexts).sort()).toEqual(["permission", "plan", "question.multi", "question.multi_next", "question.other_field", "question.review", "question.single", "question.tabs"]);
  });
  it.each(rows)("$id", async ({ id, context, key, row }) => {
    const gap = await follows(context, key, row);
    const known = KNOWN_GAPS[`${context} ${JSON.stringify(key)}`];
    if (gap === null) expect(known, `${id} now follows Claude Code: remove it from KNOWN_GAPS`).toBeUndefined();
    else expect(known, `${id} differs from Claude Code and is not in KNOWN_GAPS: ${gap}`).toBeDefined();
  });
  it("KNOWN_GAPS only names rows of the table", () => {
    const ids = new Set(rows.map((r) => `${r.context} ${JSON.stringify(r.key)}`));
    for (const id of Object.keys(KNOWN_GAPS)) expect(ids.has(id), `${id} is not a row of keys.json`).toBe(true);
  });
});
