import { describe, expect, it } from "vitest";
import { attachmentName, clipboardImages, expandLabels, insertAt, mentionText, mentionWithLabels, pastedName } from "./attach";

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
  it("takes the images of a clipboard read and names them like a pasted screenshot", async () => {
    const png = new Blob([new Uint8Array([137, 80, 78, 71])], { type: "image/png" });
    const items = [
      { types: ["text/plain"], getType: () => Promise.reject(new Error("not asked")) },
      { types: ["text/html", "image/png"], getType: (t: string) => (t === "image/png" ? Promise.resolve(png) : Promise.reject(new Error(t))) },
    ];
    const files = await clipboardImages(items);
    expect(files.map((f) => [f.type, f.size])).toEqual([["image/png", 4]]);
    expect(attachmentName(files[0], at, 0)).toBe("pasted-20261202-090507.png");
  });
});

describe("image labels", () => {
  it("names pasted images [Image #n] in the box and expands them to paths on send", () => {
    const a = mentionWithLabels(["pasted-1.png", "notes.txt"], "look", {});
    expect(a.text).toBe("[Image #1] @in/notes.txt");
    const b = mentionWithLabels(["pasted-2.jpg"], "look [Image #1] @in/notes.txt", a.labels);
    expect(b.text).toBe("[Image #2]");
    expect(expandLabels("look [Image #1] and [Image #2], not [Image #9]", b.labels)).toBe("look @in/pasted-1.png and @in/pasted-2.jpg, not [Image #9]");
  });
  it("starts again at 1 when the box no longer holds a label", () => {
    const a = mentionWithLabels(["x.png"], "", { "[Image #1]": "in/old.png" });
    expect(a.text).toBe("[Image #1]");
    expect(a.labels["[Image #1]"]).toBe("in/x.png");
  });
});
