export interface Step {
  key: string;
  action: string;
  context?: string;
}

export interface Scenario {
  id: string;
  context: string;
  mode: "default" | "plan";
  prompt: string;
  steps: Step[];
}

const ASK = "Use the AskUserQuestion tool exactly once, with ";
const ONE = `${ASK}one question (header Color, text Which color?) with exactly the options Red and Blue. Do nothing else first.`;
const TWO = `${ASK}two questions in the one call: Question 1 (header Color, text Which color?) options Red and Blue; Question 2 (header Fruit, text Which fruits?, multiSelect true) options Apple, Pear and Plum. Do nothing else first.`;
const bash = (n: string) => `Use the Bash tool to run exactly this command: mkdir ${n} . Then reply with just: done`;

const PLAN = "Plan in two short steps how to create a file plan.txt containing hi, then present the plan for my approval.";

const s = (key: string, action: string, context?: string): Step => (context ? { key, action, context } : { key, action });

export const SCENARIOS: Scenario[] = [
  {
    id: "single-keys",
    context: "question.single",
    mode: "default",
    prompt: ONE,
    steps: [s("ArrowDown", "move:down"), s("ArrowUp", "move:up"), s("ArrowRight", "none"), s("ArrowLeft", "none"), s("Tab", "none"), s("2", "pick:2")],
  },
  { id: "single-type", context: "question.single", mode: "default", prompt: ONE, steps: [s("h", "type_other"), s("Escape", "cancel")] },
  { id: "single-enter", context: "question.single", mode: "default", prompt: ONE, steps: [s("Enter", "submit")] },
  { id: "single-escape", context: "question.single", mode: "default", prompt: ONE, steps: [s("Escape", "cancel")] },
  {
    id: "other-keys",
    context: "question.other_field",
    mode: "default",
    prompt: ONE,
    steps: [s("ArrowDown", "move:down", "question.single"), s("ArrowDown", "move:down", "question.single"), s("g", "type_other"), s("2", "type_other"), s("ArrowLeft", "none"), s("ArrowUp", "move:up")],
  },
  {
    id: "other-enter",
    context: "question.other_field",
    mode: "default",
    prompt: ONE,
    steps: [s("ArrowDown", "move:down", "question.single"), s("ArrowDown", "move:down", "question.single"), s("g", "type_other"), s("Enter", "submit")],
  },
  {
    id: "other-escape",
    context: "question.other_field",
    mode: "default",
    prompt: ONE,
    steps: [s("ArrowDown", "move:down", "question.single"), s("ArrowDown", "move:down", "question.single"), s("g", "type_other"), s("Escape", "cancel")],
  },
  {
    id: "tabs-keys",
    context: "question.tabs",
    mode: "default",
    prompt: TWO,
    steps: [s("ArrowRight", "next_tab"), s("ArrowLeft", "prev_tab"), s("Tab", "next_tab"), s("Shift+Tab", "prev_tab"), s("ArrowDown", "move:down"), s("ArrowUp", "move:up"), s("1", "pick:1")],
  },
  {
    id: "multi-keys",
    context: "question.multi",
    mode: "default",
    prompt: TWO,
    steps: [s("ArrowRight", "next_tab", "question.tabs"), s(" ", "toggle"), s("ArrowDown", "move:down"), s("Enter", "toggle"), s("2", "toggle"), s("ArrowDown", "move:down"), s("ArrowDown", "move:down"), s("ArrowDown", "move:down")],
  },
  {
    id: "multi-next",
    context: "question.multi_next",
    mode: "default",
    prompt: TWO,
    steps: [s("ArrowRight", "next_tab", "question.tabs"), s("ArrowDown", "move:down", "question.multi"), s("ArrowDown", "move:down", "question.multi"), s("ArrowDown", "move:down", "question.multi"), s("ArrowDown", "move:down", "question.multi"), s("Enter", "next_tab")],
  },
  {
    id: "review-keys",
    context: "question.review",
    mode: "default",
    prompt: TWO,
    steps: [s("ArrowRight", "next_tab", "question.tabs"), s("ArrowRight", "next_tab", "question.multi"), s("ArrowDown", "move:down"), s("ArrowUp", "move:up"), s("2", "pick:2")],
  },
  {
    id: "review-submit",
    context: "question.review",
    mode: "default",
    prompt: TWO,
    steps: [s("ArrowRight", "next_tab", "question.tabs"), s("ArrowRight", "next_tab", "question.multi"), s("Enter", "submit")],
  },
  { id: "perm-keys", context: "permission", mode: "default", prompt: bash("fa"), steps: [s("ArrowDown", "move:down"), s("ArrowUp", "move:up"), s("ArrowRight", "none"), s("1", "pick:1")] },
  { id: "perm-amend", context: "permission", mode: "default", prompt: bash("ff"), steps: [s("Tab", "amend"), s("Escape", "cancel")] },
  { id: "perm-enter", context: "permission", mode: "default", prompt: bash("fc"), steps: [s("Enter", "submit")] },
  { id: "perm-deny", context: "permission", mode: "default", prompt: bash("fd"), steps: [s("4", "pick:4")] },
  { id: "perm-escape", context: "permission", mode: "default", prompt: bash("fe"), steps: [s("Escape", "cancel")] },
  { id: "perm-always", context: "permission", mode: "default", prompt: bash("fb"), steps: [s("2", "allow_always")] },
  {
    id: "plan-keys",
    context: "plan",
    mode: "plan",
    prompt: PLAN,
    steps: [s("ArrowDown", "move:down"), s("ArrowUp", "move:up"), s("ArrowRight", "none"), s("Escape", "cancel")],
  },
  { id: "plan-enter", context: "plan", mode: "plan", prompt: PLAN, steps: [s("Enter", "submit")] },
  { id: "plan-pick", context: "plan", mode: "plan", prompt: PLAN, steps: [s("2", "pick:2")] },
];
