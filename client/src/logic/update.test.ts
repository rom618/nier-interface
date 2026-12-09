import { describe, expect, it } from "vitest";
import { CLIENT_API, IDLE_RELAUNCH_MS, decideUpdate, isBusy } from "./update";

const base = { installedNewer: false, serverApi: CLIENT_API, busy: false, idleMs: 0 };

describe("decideUpdate", () => {
  it("does nothing when the installed client is the running one", () => {
    expect(decideUpdate(base)).toBe("none");
    expect(decideUpdate({ ...base, busy: true })).toBe("none");
  });
  it("does nothing before the server has said hello", () => {
    expect(decideUpdate({ ...base, serverApi: null })).toBe("none");
  });
  it("relaunches at once when a newer client is installed and the person is idle", () => {
    expect(decideUpdate({ ...base, installedNewer: true })).toBe("relaunch");
  });
  it("shows the banner while the person is busy, then relaunches after 30 s without input", () => {
    expect(decideUpdate({ ...base, installedNewer: true, busy: true, idleMs: 1000 })).toBe("banner");
    expect(decideUpdate({ ...base, installedNewer: true, busy: true, idleMs: IDLE_RELAUNCH_MS - 1 })).toBe("banner");
    expect(decideUpdate({ ...base, installedNewer: true, busy: true, idleMs: IDLE_RELAUNCH_MS })).toBe("relaunch");
  });
  it("shows the banner, never an automatic relaunch, when the server API differs (older or newer)", () => {
    for (const serverApi of [CLIENT_API - 1, CLIENT_API + 1]) {
      expect(decideUpdate({ ...base, serverApi })).toBe("banner");
      expect(decideUpdate({ ...base, serverApi, idleMs: 10 * IDLE_RELAUNCH_MS })).toBe("banner");
    }
  });
  it("a newer client wins over an API mismatch", () => {
    expect(decideUpdate({ ...base, serverApi: CLIENT_API + 1, installedNewer: true })).toBe("relaunch");
  });
});

describe("isBusy", () => {
  const idle = { draft: "", forms: {}, modalOpen: false, dragging: false };
  it("is idle with an empty or blank composer and nothing open", () => {
    expect(isBusy(idle)).toBe(false);
    expect(isBusy({ ...idle, draft: "  \n" })).toBe(false);
  });
  it("is busy with a draft, an answered form, a modal or a drag", () => {
    expect(isBusy({ ...idle, draft: "hi" })).toBe(true);
    expect(isBusy({ ...idle, forms: { 1: { idx: 0, answers: { 0: { sel: 1 } } } } })).toBe(true);
    expect(isBusy({ ...idle, forms: { 1: { idx: 0, answers: {}, msg: "note" } } })).toBe(true);
    expect(isBusy({ ...idle, forms: { 1: { idx: 0, answers: {} } } })).toBe(false);
    expect(isBusy({ ...idle, modalOpen: true })).toBe(true);
    expect(isBusy({ ...idle, dragging: true })).toBe(true);
  });
});
