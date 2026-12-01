import { describe, expect, it } from "vitest";
import { accountsFromRows } from "./accounts";

describe("accounts", () => {
  it("maps each thread to the account that serves it, null when unknown", () => {
    const acc = accountsFromRows([{ thread_id: 10, account: null }, { thread_id: 11, account: "Rom Ciel" }, { thread_id: 12 }]);
    expect(acc[11]).toBe("Rom Ciel");
    expect(acc[10]).toBeNull();
    expect(acc[12]).toBeNull();
  });
});
