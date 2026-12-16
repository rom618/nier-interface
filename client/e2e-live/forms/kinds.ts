import { copyFileSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { textOf } from "../live";
import type { Json } from "./shape";

export interface ToolOutcome {
  isError: boolean;
  text: string;
}

export function toolOutcome(lines: any[], match: (name: string) => boolean): ToolOutcome | null {
  const uses = new Map<string, string>();
  for (const l of lines) {
    const c = l?.message?.content;
    if (l.type !== "assistant" || !Array.isArray(c)) continue;
    for (const part of c) if (part?.type === "tool_use") uses.set(part.id, part.name);
  }
  for (const l of lines) {
    const c = l?.message?.content;
    if (l.type !== "user" || !Array.isArray(c)) continue;
    for (const part of c) {
      if (part?.type !== "tool_result" || !match(uses.get(part.tool_use_id) ?? "")) continue;
      const body = typeof part.content === "string" ? part.content : Array.isArray(part.content) ? part.content.map((x: any) => x?.text ?? "").join("") : "";
      return { isError: part.is_error === true, text: body };
    }
  }
  return null;
}

export interface FormKind {
  name: string;
  mode: "default" | "plan";
  waitsFor: (payload: any, kind: string) => boolean;
  prompt: string;
  setup?: (folder: string) => void;
  approvesProjectMcp?: boolean;
  nativeConfirm?: { expect: string; keys: string[] };
  answer: (payload: any) => { choice?: string; note?: string; answers?: Record<string, string> };
  decision: (payload: any) => Json;
  accepted: (lines: any[], folder: string) => string | null;
}

const ask = (parts: string) => `Use the AskUserQuestion tool exactly once, with ${parts} Do nothing else first. After I answer, reply with just: thanks`;

const toolIs = (name: string) => (p: any, kind: string) => kind === "permission" && p?.tool_name === name;
const questionOf = (p: any, i = 0): string => p.questions[i].question;

const allowed = (): Json => ({ allow: true });

const okTool = (match: (n: string) => boolean) => (lines: any[]): string | null => {
  const r = toolOutcome(lines, match);
  return r && !r.isError ? r.text.slice(0, 200) : null;
};

const asked = (mustInclude: string[]) => (lines: any[]): string | null => {
  const r = toolOutcome(lines, (n) => n === "AskUserQuestion");
  return r && !r.isError && mustInclude.every((s) => r.text.includes(s)) ? r.text.slice(0, 400) : null;
};

const formDecision = (answers: (p: any) => Record<string, string>) => (p: any): Json => ({ allow: true, updated_input: { questions: p.questions, answers: answers(p) } });

export const KINDS: FormKind[] = [
  {
    name: "permission-bash",
    mode: "default",
    waitsFor: toolIs("Bash"),
    prompt: "Use the Bash tool to run exactly this command: mkdir forms-dir . Then reply with just: done",
    answer: () => ({ choice: "allow" }),
    decision: allowed,
    accepted: okTool((n) => n === "Bash"),
  },
  {
    name: "permission-edit",
    mode: "default",
    waitsFor: toolIs("Edit"),
    prompt: "Use the Edit tool to replace the word one with the word two in notes.txt (read it first). Then reply with just: done",
    setup: (folder) => writeFileSync(join(folder, "notes.txt"), "one\n"),
    answer: () => ({ choice: "allow" }),
    decision: allowed,
    accepted: okTool((n) => n === "Edit"),
  },
  {
    name: "permission-write",
    mode: "default",
    waitsFor: toolIs("Write"),
    prompt: "Use the Write tool to create the file created.txt containing the single word hello. Then reply with just: done",
    answer: () => ({ choice: "allow" }),
    decision: allowed,
    accepted: okTool((n) => n === "Write"),
  },
  {
    name: "permission-webfetch",
    mode: "default",
    waitsFor: toolIs("WebFetch"),
    prompt: "Use the WebFetch tool on https://example.com and reply with just the page title.",
    answer: () => ({ choice: "allow" }),
    decision: allowed,
    accepted: okTool((n) => n === "WebFetch"),
  },
  {
    name: "permission-mcp",
    mode: "default",
    approvesProjectMcp: true,
    waitsFor: (p, kind) => kind === "permission" && String(p?.tool_name).startsWith("mcp__"),
    prompt: "Call the MCP tool echo from the formsrec server once with the text hello, then reply with just: done",
    setup: (folder) => {
      copyFileSync(join(dirname(fileURLToPath(import.meta.url)), "mcp_echo.py"), join(folder, "mcp_echo.py"));
      writeFileSync(join(folder, ".mcp.json"), JSON.stringify({ mcpServers: { formsrec: { command: "python3", args: [join(folder, "mcp_echo.py")] } } }));
    },
    answer: () => ({ choice: "allow" }),
    decision: allowed,
    accepted: okTool((n) => n.startsWith("mcp__")),
  },
  {
    name: "question-single",
    mode: "default",
    waitsFor: (p, kind) => kind === "question" && !!p.questions,
    prompt: ask("one question (header Color, text Which color?) with exactly the options Red and Blue."),
    answer: (p) => ({ answers: { [questionOf(p)]: "Blue" } }),
    decision: formDecision((p) => ({ [questionOf(p)]: "Blue" })),
    accepted: asked(["Blue"]),
  },
  {
    name: "question-multi",
    mode: "default",
    waitsFor: (p, kind) => kind === "question" && !!p.questions,
    prompt: ask("one question (header Fruit, text Which fruits?, multiSelect true) with exactly the options Apple, Pear and Plum."),
    answer: (p) => ({ answers: { [questionOf(p)]: "Apple, Plum" } }),
    decision: formDecision((p) => ({ [questionOf(p)]: "Apple, Plum" })),
    accepted: asked(["Apple", "Plum"]),
  },
  {
    name: "question-tabs",
    mode: "default",
    waitsFor: (p, kind) => kind === "question" && !!p.questions,
    prompt: ask("two questions in the one call: Question 1 (header Color) options Red and Blue; Question 2 (header Shape) options Circle and Square."),
    answer: (p) => ({ answers: { [questionOf(p, 0)]: "Blue", [questionOf(p, 1)]: "Square" } }),
    decision: formDecision((p) => ({ [questionOf(p, 0)]: "Blue", [questionOf(p, 1)]: "Square" })),
    accepted: asked(["Blue", "Square"]),
  },
  {
    name: "question-other",
    mode: "default",
    waitsFor: (p, kind) => kind === "question" && !!p.questions,
    prompt: ask("one question (header Color, text Which color?) with exactly the options Red and Blue."),
    answer: (p) => ({ answers: { [questionOf(p)]: "Green with a hint of teal" } }),
    decision: formDecision((p) => ({ [questionOf(p)]: "Green with a hint of teal" })),
    accepted: asked(["Green with a hint of teal"]),
  },
  {
    name: "question-button",
    mode: "default",
    waitsFor: (p, kind) => kind === "question" && !p.questions,
    prompt: "Call the nier signal tool once with verb question and text Ship it now? and no data. After I answer, reply with just: thanks",
    answer: () => ({ note: "yes, ship it" }),
    decision: () => ({ paste: "Answer to question #<id>: yes, ship it" }),
    accepted: (lines) => {
      const hit = lines.map(textOf).find((t) => t.includes("Answer to question #") && t.includes("yes, ship it"));
      return hit ? hit.slice(0, 200) : null;
    },
  },
  {
    name: "plan-approval",
    mode: "plan",
    waitsFor: toolIs("ExitPlanMode"),
    nativeConfirm: { expect: "Ready to code?", keys: ["Down", "Enter"] },
    prompt: "Plan in two short steps how to create a file plan.txt containing hi, then present the plan for my approval.",
    answer: () => ({ choice: "allow" }),
    decision: allowed,
    accepted: okTool((n) => n === "ExitPlanMode"),
  },
];
