import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as api from "../api/client";
import type { Item, Roadmap } from "../api/types";
import { handleStream, refreshRoadmap, showRoadmap } from "./actions";
import { getState, resetStore, set } from "./store";

const chapter = (topic_id: number) => ({ topic_id, name: `t${topic_id}`, done: 0, total: 0, nodes: [], loose: [] });
const item: Item = { id: 1, kind: "later", text: "x", short: "x", topic_id: 1, thread_id: 1, blocking: false, created: 1, owner: "agent" };

beforeEach(() => {
  resetStore();
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("road map store", () => {
  it("UC-roadmap-4: a burst of item messages fetches the map once, and only while it is shown", async () => {
    const get = vi.spyOn(api, "getRoadmap").mockResolvedValue({ chapters: [] });
    handleStream({ type: "item", data: item });
    await vi.advanceTimersByTimeAsync(1000);
    expect(get).not.toHaveBeenCalled();
    set({ view: "roadmap" });
    handleStream({ type: "item", data: item });
    handleStream({ type: "item", data: item });
    await vi.advanceTimersByTimeAsync(1000);
    expect(get).toHaveBeenCalledTimes(1);
  });

  it("UC-roadmap-4: a failed fetch keeps the last map", async () => {
    const map: Roadmap = { chapters: [chapter(1)] };
    vi.spyOn(api, "getRoadmap").mockResolvedValueOnce(map).mockRejectedValueOnce(new Error("down"));
    await refreshRoadmap();
    await refreshRoadmap();
    expect(getState().roadmap).toBe(map);
    expect(getState().roadError).toBe("down");
  });

  it("UC-roadmap-4: the current topic is asked for when the list of all topics leaves it out", async () => {
    const get = vi.spyOn(api, "getRoadmap").mockImplementation(async (topic) => ({ chapters: [chapter(topic ?? 2)] }));
    set({ roadTopic: 7 });
    await refreshRoadmap();
    expect(get.mock.calls).toEqual([[], [7]]);
    expect(getState().roadmap?.chapters.map((c) => c.topic_id)).toEqual([7, 2]);
  });

  it("UC-roadmap-4: opening the view starts on all topics when no conversation is open", () => {
    vi.spyOn(api, "getRoadmap").mockResolvedValue({ chapters: [] });
    showRoadmap(true);
    expect(getState()).toMatchObject({ view: "roadmap", roadTopic: "all" });
    showRoadmap(false);
    expect(getState().view).toBe("chat");
  });
});
