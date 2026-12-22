import { expect, it, vi } from "vitest";
import { invoke } from "./host";
import { sessionMcpRuntime } from "./runtime";

vi.mock("./host", () => ({ invoke: vi.fn() }));

it("requests the focused session only and validates the runtime wire fields", async () => {
  const rows = [{ name: "atlas-wiki", state: "running", pid: 4050, toolCount: 3,
    startupMs: 12, calls: 1, lastCallMs: 1797900000000, lastCallFailed: false }];
  vi.mocked(invoke).mockResolvedValueOnce(rows).mockResolvedValueOnce(null)
    .mockResolvedValueOnce([{ ...rows[0], lastCallMs: 9e15 }])
    .mockResolvedValueOnce({ servers: rows });
  expect(await sessionMcpRuntime()).toEqual(rows);
  expect(invoke).toHaveBeenCalledWith("session_mcp_runtime");
  expect(await sessionMcpRuntime()).toBeNull();
  await expect(sessionMcpRuntime()).rejects.toThrow("Invalid MCP runtime response");
  await expect(sessionMcpRuntime()).rejects.toThrow("Invalid MCP runtime response");
});
