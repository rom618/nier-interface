import { describe, expect, it } from "vitest";
import { DEFAULT_PREFS, parsePrefs } from "./prefs";
import { parseSideViews, sideViewOf, withSideView } from "./sideView";

describe("left column view per thread", () => {
  it("defaults to Tasks & background, also with no thread", () => {
    expect(sideViewOf({}, 6)).toBe("agents");
    expect(sideViewOf({ 6: "files" }, null)).toBe("agents");
  });

  it("keeps the chosen view per thread and stores only the non-default ones", () => {
    const v = withSideView({}, 6, "files");
    expect(sideViewOf(v, 6)).toBe("files");
    expect(sideViewOf(v, 7)).toBe("agents");
    expect(withSideView(v, 6, "agents")).toEqual({});
  });

  it("reads back what was saved and ignores anything else", () => {
    expect(parseSideViews(JSON.stringify(withSideView({}, 6, "files")))).toEqual({ 6: "files" });
    expect(parseSideViews('{"6":"docs","7":"files","8":true}')).toEqual({ 7: "files" });
    expect(parseSideViews("not json")).toEqual({});
    expect(parseSideViews(null)).toEqual({});
  });

  it("ignores the old open or closed tasks preference kept in saved prefs", () => {
    expect(parsePrefs(JSON.stringify({ ...DEFAULT_PREFS, tasksOpen: false }))).toEqual(DEFAULT_PREFS);
  });
});
