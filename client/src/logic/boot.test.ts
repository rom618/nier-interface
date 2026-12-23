import { describe, expect, it } from "vitest";
import type { BootHealthOut } from "../api/types";
import { bootLine } from "./boot";

const base: BootHealthOut = { ok: false, phase: "migrating", step: "open", since: 1, pid: 3, build: "b", api: 1, error: "Nier is starting" };

describe("bootLine", () => {
  it("says how far the copy is", () => {
    const l = bootLine({ ...base, step: "backup", done: 312 * 1024 ** 2, total: 1033 * 1024 ** 2, pending: [43] });
    expect([l.text, l.detail]).toEqual(["Updating the database", "copying 312 / 1033 MB"]);
    expect(l.why).toContain("can take several minutes");
  });
  it("lists the migrations being applied", () => {
    const l = bootLine({ ...base, step: "migrate", pending: [43, 44] });
    expect([l.text, l.detail]).toEqual(["Updating the database", "applying 43, 44"]);
  });
  it("says Nier is starting while the database opens", () => {
    const l = bootLine(base);
    expect([l.text, l.detail]).toEqual(["Nier is starting", "opening the database"]);
  });
  it("says Nier is starting during the startup tasks", () => {
    const l = bootLine({ ...base, step: "startup" });
    expect([l.text, l.detail]).toEqual(["Nier is starting", "startup tasks"]);
  });
});
