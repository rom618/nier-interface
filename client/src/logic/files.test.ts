import { describe, expect, it } from "vitest";
import { fmtSize, newestFirst, previewKind, rawPath, uploadPath, validUploadName } from "./files";

describe("topic files", () => {
  it("picks the preview by extension", () => {
    expect(previewKind("out/report.html")).toBe("html");
    expect(previewKind("out/a.MD")).toBe("md");
    expect(previewKind("out/shot.png")).toBe("image");
    expect(previewKind("out/log.txt")).toBe("text");
    expect(previewKind("out/data.bin")).toBe("other");
    expect(previewKind("out/.hidden")).toBe("other");
  });
  it("lists newest first", () => {
    const e = (path: string, mtime: number) => ({ path, mtime, size: 1, dir: "out" });
    expect(newestFirst([e("out/a", 1), e("out/b", 3), e("out/c", 2)]).map((x) => x.path)).toEqual(["out/b", "out/c", "out/a"]);
  });
  it("rejects names the server would refuse", () => {
    expect(validUploadName("a.txt")).toBe(true);
    expect(validUploadName("../a")).toBe(false);
    expect(validUploadName(".env")).toBe(false);
    expect(validUploadName("x".repeat(201))).toBe(false);
    expect(validUploadName("")).toBe(false);
  });
  it("formats sizes and encodes paths", () => {
    expect(fmtSize(12)).toBe("12 B");
    expect(fmtSize(2048)).toBe("2.0 KB");
    expect(fmtSize(5 * 1024 * 1024)).toBe("5.0 MB");
    expect(rawPath(3, "out/a b.html")).toBe("/api/topics/3/folder/raw?path=out%2Fa%20b.html");
    expect(uploadPath(3, "a b.txt", true)).toBe("/api/topics/3/folder/in/a%20b.txt?replace=true");
  });
});
