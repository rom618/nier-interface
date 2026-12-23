import { describe, expect, it } from "vitest";
import { bytesStr, diskLine, diskTitle, outageText, serverLine } from "./disk";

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
  it("says the space is back while the episode is still held", () => {
    expect(diskLine({ ...ok, full: true, low: true, free_bytes: 10 * 1024 ** 3 })).toBe("Disk full: space is back, resuming…");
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
  const h = { ok: true, workers: 2, db: true, disk_full: false, disk_free: 50e9, delivering: 0, build: "b", api: 1, phase: "ready" as const, pid: 1 };
  it("names why the server is not healthy", () => {
    expect(serverLine(h)).toBe("running, 2 agents live");
    expect(serverLine({ ...h, ok: false, disk_full: true, disk_free: 1024 * 1024 })).toBe("not healthy, disk full (1 MB free)");
    expect(serverLine({ ...h, ok: false, db: false })).toBe("not healthy, database not answering");
    expect(serverLine({ ...h, ok: false })).toBe("not healthy");
    expect(serverLine({ ok: false, phase: "migrating", step: "backup", since: 1, done: 312 * 1024 ** 2, total: 1033 * 1024 ** 2, pid: 2, build: "b", api: 1, error: "the database is being updated" })).toBe("Updating the database, copying 312 / 1033 MB");
  });
});

describe("outageText", () => {
  it("shows local clock times for an outage within one day", () => {
    const from = new Date(2026, 11, 11, 14, 24).getTime();
    const to = new Date(2026, 11, 11, 14, 37).getTime();
    expect(outageText(from, to)).toBe("Disk was full from 14:24 to 14:37: what the agent did meanwhile was not saved here; ask it to sum up.");
  });
  it("adds the date to both times when the outage crosses midnight", () => {
    const from = new Date(2026, 11, 11, 23, 50).getTime();
    const to = new Date(2026, 11, 12, 0, 10).getTime();
    const day = (ms: number) => new Date(ms).toLocaleDateString(undefined, { month: "short", day: "numeric" });
    expect(outageText(from, to)).toBe(`Disk was full from ${day(from)} 23:50 to ${day(to)} 00:10: what the agent did meanwhile was not saved here; ask it to sum up.`);
  });
});
