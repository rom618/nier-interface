import { describe, expect, it } from "vitest";
import { attachmentName, insertAt, mentionText, pastedName } from "./attach";

const at = new Date(2026, 11, 2, 9, 5, 7);

describe("attach", () => {
  it("names a pasted image by time and type, and numbers a clash", () => {
    expect(pastedName("image/png", at, 0)).toBe("pasted-20261202-090507.png");
    expect(pastedName("image/jpeg", at, 2)).toBe("pasted-20261202-090507-2.jpg");
  });
  it("keeps a real file name, renames a generic image name", () => {
    expect(attachmentName({ name: "image.png", type: "image/png" }, at, 0)).toBe("pasted-20261202-090507.png");
    expect(attachmentName({ name: "shot.png", type: "image/png" }, at, 0)).toBe("shot.png");
    expect(attachmentName({ name: "shot.png", type: "image/png" }, at, 1)).toBe("shot-1.png");
    expect(attachmentName({ name: ".hidden", type: "text/plain" }, at, 0)).toBeNull();
  });
  it("mentions files the way the @ completion does", () => {
    expect(mentionText(["a.png", "b.png"])).toBe("@in/a.png @in/b.png");
  });
  it("inserts at the caret with a space on each side", () => {
    expect(insertAt("look", 4, "@in/a.png")).toEqual({ value: "look @in/a.png ", caret: 15 });
    expect(insertAt("a b", 2, "@in/x")).toEqual({ value: "a @in/x b", caret: 8 });
    expect(insertAt("", 0, "@in/x").value).toBe("@in/x ");
  });
});
