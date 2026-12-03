import { describe, expect, it } from "vitest";
import { blocksWrite, meChanged, mirrorLine, NOT_READ_ONLY } from "./readonly";

describe("read-only guard", () => {
  it("lets every method through when the view can write", () => {
    for (const m of ["GET", "POST", "PUT", "PATCH", "DELETE"]) expect(blocksWrite(false, m)).toBe(false);
  });
  it("refuses everything but GET and HEAD when read-only", () => {
    expect(blocksWrite(true, "GET")).toBe(false);
    expect(blocksWrite(true, "head")).toBe(false);
    for (const m of ["POST", "PUT", "PATCH", "DELETE", "post"]) expect(blocksWrite(true, m)).toBe(true);
  });
});

describe("mirror line", () => {
  it("shows the snapshot time as hours and minutes", () => {
    const t = new Date(2026, 11, 3, 9, 5).getTime();
    expect(mirrorLine(t)).toBe("Copy from 09:05, mikaela is offline");
  });
  it("still says it is a copy without a time", () => {
    expect(mirrorLine(null)).toContain("Copy");
  });
  it("detects a new snapshot or a mode change", () => {
    const a = { read_only: true, mirror: true, as_of: 1 };
    expect(meChanged(a, { ...a })).toBe(false);
    expect(meChanged(a, { ...a, as_of: 2 })).toBe(true);
    expect(meChanged(NOT_READ_ONLY, a)).toBe(true);
  });
});
