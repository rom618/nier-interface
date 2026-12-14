import { describe, expect, it } from "vitest";
import { bytesStr, diskLine, diskTitle, serverLine } from "./disk";

const ok = { full: false, low: false, free_bytes: 50e9, path: "/" };

describe("diskLine", () => {
  it("shows nothing while there is room", () => {
    expect(diskLine(ok)).toBeNull();
    expect(diskLine(null)).toBeNull();
  });
  it("says the disk is full with the free space and the path", () => {
    const l = diskLine({ full: true, low: true, free_bytes: 120 * 1024 * 1024, path: "/home" });
    expect(l).toBe("Disk full: 120 MB free on /home — agent replies can't be saved. Free space; Nier resumes by itself.");
    expect(diskLine({ ...ok, full: true, low: true, free_bytes: 0 })).toContain("Disk full: 0 B free on /");
  });
  it("only warns when low", () => {
    expect(diskLine({ ...ok, low: true, free_bytes: 3.2 * 1024 ** 3 })).toBe("Disk almost full: 3.2 GB free on /");
  });
});

describe("diskTitle", () => {
  it("gives the exact byte count and the path", () => {
    expect(diskTitle({ full: true, low: true, free_bytes: 125829120, path: "/home" })).toContain("125,829,120 bytes free on /home");
  });
});

describe("bytesStr", () => {
  it("scales", () => {
    expect(bytesStr(1023)).toBe("1023 B");
    expect(bytesStr(1536)).toBe("1.5 KB");
    expect(bytesStr(5 * 1024 ** 3)).toBe("5 GB");
  });
});

describe("serverLine", () => {
  const h = { ok: true, workers: 2, db: true, disk_full: false, disk_free: 50e9, build: "b", api: 1 };
  it("names why the server is not healthy", () => {
    expect(serverLine(h)).toBe("running, 2 agents live");
    expect(serverLine({ ...h, ok: false, disk_full: true, disk_free: 1024 * 1024 })).toBe("not healthy, disk full (1 MB free)");
    expect(serverLine({ ...h, ok: false, db: false })).toBe("not healthy, database not answering");
    expect(serverLine({ ...h, ok: false })).toBe("not healthy");
  });
});
