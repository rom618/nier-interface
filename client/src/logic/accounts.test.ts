import { describe, expect, it } from "vitest";
import type { Topic, UsageAccount } from "../api/types";
import { accountIndex, accountInitials, accountsFromRows, topicAccount } from "./accounts";

const usage = [{ name: "Rom", rows: [] }, { name: "Rom Ciel", rows: [] }] as UsageAccount[];
const topic = { id: 1, threads: [{ id: 10, parent_thread_id: null }, { id: 11, parent_thread_id: null }] } as unknown as Topic;

describe("accounts", () => {
  it("takes initials from the chip name", () => {
    expect(accountInitials("Rom")).toBe("R");
    expect(accountInitials("Rom Ciel")).toBe("RC");
  });
  it("colors by the position of the account chip", () => {
    expect(accountIndex(usage, "Rom")).toBe(0);
    expect(accountIndex(usage, "Rom Ciel")).toBe(1);
    expect(accountIndex(usage, "Other")).toBe(2);
  });
  it("shows the open thread's account, else the first thread that has one", () => {
    const acc = accountsFromRows([{ thread_id: 10, account: null }, { thread_id: 11, account: "Rom Ciel" }]);
    expect(topicAccount(topic, acc, 11)).toBe("Rom Ciel");
    expect(topicAccount(topic, acc, 10)).toBe("Rom Ciel");
    expect(topicAccount(topic, {}, 10)).toBeNull();
  });
});
