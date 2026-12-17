import { describe, expect, it } from "vitest";
import { rememberBrowserSite, reduceAutomationEvent } from "./browserAutomation";

describe("rememberBrowserSite", () => {
  const origin = "https://test.example.org:443";

  it("stores only the exact site and the chosen ceiling", () => {
    const policy = rememberBrowserSite({ scope: "all", sites: [] }, origin, "read");
    expect(policy.sites).toEqual([{ pattern: origin, access: "read" }]);
    expect(() => rememberBrowserSite(policy, origin, "interact")).toThrow("ORIGIN_DENIED");
  });

  it("never saves a trusted grant as a site permission", () => {
    const policy = rememberBrowserSite({ scope: "all", sites: [] }, origin, "trusted");
    expect(policy.sites).toEqual([{ pattern: origin, access: "interact" }]);
  });

  it("rejects a stale save after scope changes", () => {
    expect(() => rememberBrowserSite(undefined, origin, "read")).toThrow();
    expect(() => rememberBrowserSite({ scope: "trusted", sites: [] }, origin, "read")).toThrow();
  });
});

describe("reduceAutomationEvent", () => {
  it("drops an older generation and a repeated sequence", () => {
    expect(reduceAutomationEvent(2, 4, { generation: 3, seq: 9 }).accept).toBe(false);
    expect(reduceAutomationEvent(2, 4, { generation: 4, seq: 2 }).accept).toBe(false);
  });

  it("accepts the next sequence and marks a gap", () => {
    expect(reduceAutomationEvent(2, 4, { generation: 4, seq: 3 })).toEqual({
      accept: true,
      gap: false,
      nextSeq: 3,
    });
    expect(reduceAutomationEvent(2, 4, { generation: 4, seq: 5 }).gap).toBe(true);
  });
});
