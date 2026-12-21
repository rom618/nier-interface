import { describe, expect, it } from "vitest";
import type { CommandView, EngineView } from "../api/types";
import { adaptEvent } from "../api/adapt";
import { engineAtDigit, initialEngine, pickable, stepEngine, allowedCommands, autoNotice, canResume, engineBadge, engineLabel, engineTags, isAuto, capsOf, commandAllowed, enginesMap, lastSwapKey, metaShown, providerOf, resumeLabel, swapLine } from "./engines";
import { groupEvents } from "./events";

const CLAUDE = ["resume", "fork", "compact", "background", "tasks", "forms", "statusline", "permission_hold", "permission_modes", "warming", "models", "effort", "session_id"];
const view = (name: string, capabilities: string[]): EngineView => ({ name, label: name, capabilities, models: [], efforts: [], default_model: null, default_effort: null, models_error: null });
const engines = enginesMap([view("claude-code", CLAUDE), view("pi", ["session_id"])]);
const cmd = (name: string): CommandView => ({ name, desc: "", kind: "nier", client: true });

describe("engine capabilities", () => {
  it("UC-model-5: the whole engine view is kept, so the menu reads the models and efforts of the thread's engine", () => {
    const list = enginesMap([{ ...view("pi", ["session_id", "models", "effort"]), models: [{ id: "ccflare-codex/astra", label: "GPT Astra", group: "main", provider: "ccflare-codex" }], efforts: ["low", "high"] }]);
    expect(list.pi.models[0].provider).toBe("ccflare-codex");
    expect(list.pi.efforts).toEqual(["low", "high"]);
    expect(capsOf(list, "pi").has("models")).toBe(true);
  });

  it("finds the provider of a thread's model in its engine's list", () => {
    const list = enginesMap([{ ...view("pi", ["models"]), models: [{ id: "ccflare-codex/astra", label: "GPT Astra", group: "main", provider: "ccflare-codex" }] }]);
    expect(providerOf(list, "pi", "ccflare-codex/astra")).toBe("ccflare-codex");
    expect(providerOf(list, "pi", "qwen/x")).toBeNull();
    expect(providerOf(list, "pi", null)).toBeNull();
    expect(providerOf(list, undefined, "ccflare-codex/astra")).toBeNull();
  });

  it("come from GET /api/engines; an unknown engine has none", () => {
    expect(capsOf(engines, "claude-code").has("tasks")).toBe(true);
    expect(capsOf(engines, "pi").has("tasks")).toBe(false);
    expect(capsOf(engines, "codex").size).toBe(0);
    expect(capsOf({}, "claude-code").size).toBe(0);
  });
  it("hide the commands an engine cannot run", () => {
    const pi = capsOf(engines, "pi");
    const list = ["btw", "compact", "tasks", "model", "effort", "context", "permissions", "agents", "help", "rewind", "clear", "deploy"].map(cmd);
    expect(allowedCommands(list, pi).map((c) => c.name)).toEqual(["tasks", "help", "rewind", "clear", "deploy"]);
    expect(allowedCommands(list, capsOf(engines, "claude-code"))).toHaveLength(list.length);
    expect(commandAllowed("context", new Set(["statusline"]))).toBe(true);
    expect(commandAllowed("permissions", new Set(["permission_hold"]))).toBe(true);
  });
  it("show the model chip only with models, effort or a status line", () => {
    expect(metaShown(capsOf(engines, "pi"))).toBe(false);
    expect(metaShown(new Set(["statusline"]))).toBe(true);
  });
});

describe("swap marker", () => {
  const raw = (id: number, body: unknown) => adaptEvent({ id, thread_id: 1, seq: id, ts: new Date(2026, 11, 7, 9, 5).getTime(), kind: "marker", role: "system", body })!;
  it("keeps the session and the token count and draws the time and the resume label", () => {
    const ev = raw(3, { kind: "swap", text: "Restarted from a summary", session_id: "abc", context_tokens: 184300 });
    const block = groupEvents([ev], 0).find((b) => b.type === "marker");
    expect(block).toMatchObject({ kind: "swap", sessionId: "abc", tokens: 184300 });
    expect(swapLine("Restarted from a summary", ev.ts)).toBe("Restarted from a summary at 09:05");
    expect(swapLine("Restarted from the record (the previous agent wrote no summary)", ev.ts)).toBe("Restarted from the record (the previous agent wrote no summary) at 09:05");
    expect(resumeLabel(184300)).toBe("Resume full context (~184.3k tokens)");
    expect(resumeLabel(null)).toBe("Resume full context");
  });
  it("offers resume only on the latest swap, with a session and an engine that resumes", () => {
    const blocks = groupEvents([raw(1, { kind: "swap", text: "", session_id: "a" }), raw(2, { kind: "compact", text: "Compacted" }), raw(3, { kind: "swap", text: "", session_id: null })], 0);
    expect(lastSwapKey(blocks)).toBe("e3");
    const resumed = groupEvents([raw(1, { kind: "swap", text: "", session_id: "a" }), raw(2, { kind: "resume", text: "Resumed the full session", session_id: "a" })], 0);
    expect(lastSwapKey(resumed)).toBeNull();
    expect(canResume(capsOf(engines, "claude-code"), "a", null, "claude-code")).toBe(true);
    expect(canResume(capsOf(engines, "claude-code"), null, null, "claude-code")).toBe(false);
    expect(canResume(capsOf(engines, "pi"), "a", null, "pi")).toBe(false);
    expect(canResume(capsOf(engines, "claude-code"), "a", "pi", "claude-code")).toBe(false);
    expect(canResume(capsOf(engines, "claude-code"), "a", "claude-code", "claude-code")).toBe(true);
    const after = groupEvents([raw(1, { kind: "swap", text: "", session_id: "a" }), raw(2, { kind: "engine", text: "Engine changed", from: "claude-code", to: "pi" })], 0);
    expect(lastSwapKey(after)).toBeNull();
    const moved = groupEvents([raw(1, { kind: "swap", text: "", session_id: "a" }), raw(2, { kind: "moved", text: "2 messages moved out" })], 0);
    expect(lastSwapKey(moved)).toBeNull();
    const compact = groupEvents([raw(4, { kind: "compact", text: "x", session_id: "s" })], 0).find((b) => b.type === "marker");
    expect(compact).toMatchObject({ sessionId: null, tokens: null });
  });
});

describe("engine badge", () => {
  const list = enginesMap([{ ...view("claude-code", CLAUDE), label: "Claude Code" }, { ...view("pi", ["session_id", "models"]), label: "pi" }, { ...view("codex", ["session_id", "resume"]), label: "Codex" }]);
  it("UC-model-5: shows nothing on Claude Code, the label and the effective model on the others", () => {
    expect(engineBadge(list, { engine: "claude-code", model_effective: "opus", effort_effective: "medium" })).toBeNull();
    expect(engineBadge(list, { engine: "codex", model_effective: "astra", effort_effective: "high" })).toEqual({ label: "Codex", title: "Codex \u00b7 astra \u00b7 high" });
    expect(engineBadge(list, { engine: "pi", model_effective: null, effort_effective: null })).toEqual({ label: "pi", title: "pi" });
  });
  it("UC-model-5: warns for the engines without a permission check only", () => {
    expect(isAuto(list, "claude-code")).toBe(false);
    expect(isAuto(list, "pi")).toBe(true);
    expect(isAuto(list, "unknown")).toBe(false);
    expect(autoNotice("Codex")).toContain("Codex runs in Auto");
    expect(engineLabel(list, "codex")).toBe("Codex");
    expect(engineLabel(list, "x")).toBe("x");
  });
  it("UC-model-5: a topic lists each non-Claude engine of its threads once", () => {
    expect(engineTags({ threads: [{ engine: "claude-code" }, { engine: "pi" }, { engine: "pi" }, { engine: "codex" }] }, list).map((e) => e.label)).toEqual(["pi", "Codex"]);
    expect(engineTags({ threads: [{ engine: "claude-code" }] }, list)).toEqual([]);
  });
});

describe("engine choice", () => {
  const list = pickable(
    enginesMap([
      view("claude-code", CLAUDE),
      view("pi", ["session_id"]),
      { ...view("codex", ["session_id"]), models_error: "not signed in" },
      { ...view("agy", ["session_id"]), models_error: "slow", models: [{ id: "m", label: "m", group: "main", provider: "p" }] },
    ]),
  );
  it("marks Auto engines and disables one whose models failed to load with none cached", () => {
    expect(list.map((p) => [p.name, p.auto, p.disabled])).toEqual([["claude-code", false, false], ["pi", true, false], ["codex", true, true], ["agy", true, false]]);
    expect(list[2].reason).toBe("not signed in");
    expect(list[1].reason).toBe("");
  });
  it("preselects the preferred engine, else claude-code, else the first usable", () => {
    expect(initialEngine(list, "pi")).toBe("pi");
    expect(initialEngine(list, "codex")).toBe("claude-code");
    expect(initialEngine(list, undefined)).toBe("claude-code");
    expect(initialEngine(list.filter((p) => p.name !== "claude-code"), "codex")).toBe("pi");
  });
  it("steps with the arrows over usable engines, wrapping", () => {
    expect(stepEngine(list, "claude-code", 1)).toBe("pi");
    expect(stepEngine(list, "pi", 1)).toBe("agy");
    expect(stepEngine(list, "agy", 1)).toBe("claude-code");
    expect(stepEngine(list, "claude-code", -1)).toBe("agy");
  });
  it("picks by digit and ignores a disabled or missing one", () => {
    expect(engineAtDigit(list, "2")).toBe("pi");
    expect(engineAtDigit(list, "3")).toBeNull();
    expect(engineAtDigit(list, "9")).toBeNull();
  });
});
