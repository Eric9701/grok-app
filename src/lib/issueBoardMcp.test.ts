import { describe, expect, it } from "vitest";
import { issueMcpLiveKey, issueMcpStatusKey } from "./issueBoardMcp";

describe("issueMcpStatusKey", () => {
  it("maps known probe codes and falls back when the code is new", () => {
    expect(issueMcpStatusKey("ready")).toBe("issueBoard.mcp.code.ready");
    expect(issueMcpStatusKey("node_missing")).toBe(
      "issueBoard.mcp.code.node_missing",
    );
    expect(issueMcpStatusKey("whatever")).toBe(
      "issueBoard.mcp.code.handshake_failed",
    );
  });
});

describe("issueMcpLiveKey", () => {
  it("maps reconnect outcomes and hides an empty one", () => {
    expect(issueMcpLiveKey("hot")).toBe("issueBoard.mcp.live.hot");
    expect(issueMcpLiveKey("deferred")).toBe("issueBoard.mcp.live.deferred");
    expect(issueMcpLiveKey("")).toBeNull();
  });
});
