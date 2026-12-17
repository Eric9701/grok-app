/**
 * @vitest-environment jsdom
 */
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, renderHook } from "@testing-library/react";
import * as api from "@/lib/api";
import { emptyAgentRuntimes } from "@/lib/api/agentRuntimes";
import {
  createSessionConnectHost,
  useSessionConnect,
} from "./useSessionConnect";

describe("useSessionConnect", () => {
  afterEach(() => vi.restoreAllMocks());

  function browserDraft() {
    const host = createSessionConnectHost();
    const hostRef = { current: host };
    let epoch = 0;
    host.generalWorkspacePath = "/managed/general";
    host.currentViewFocus = () => ({ sessionId: host.viewingSessionIdRef.current, epoch });
    vi.spyOn(api, "hasHost").mockReturnValue(true);
    vi.spyOn(api, "isTauri").mockReturnValue(true);
    vi.spyOn(api, "agentRuntimesGet").mockResolvedValue(emptyAgentRuntimes());
    vi.spyOn(api, "sessionCreate").mockResolvedValue({ id: "created" });
    vi.spyOn(api, "sessionConnect").mockResolvedValue({
      ...host.session, sessionId: "created", state: "ready",
    });
    vi.spyOn(api, "sessionSend");
    const { result } = renderHook(() => useSessionConnect({
      hostRef, liveMapEnabled: false, viewedSessionId: null,
    }));
    return { host, result, navigate: () => { epoch++; } };
  }

  it("materializes an empty default-workspace chat for browser permission without a send", async () => {
    const { result } = browserDraft();
    await act(async () => {
      expect(await result.current.ensureBrowserSession(null)).toBe("created");
    });
    expect(api.sessionCreate).toHaveBeenCalledTimes(1);
    expect(api.sessionConnect).toHaveBeenCalledWith(expect.objectContaining({
      sessionId: "created", projectPath: "/managed/general",
    }));
    expect(api.sessionSend).not.toHaveBeenCalled();
  });

  it("does not use a late connection after navigating to another draft", async () => {
    const { host, result, navigate } = browserDraft();
    vi.mocked(api.sessionConnect).mockImplementation(async () => {
      navigate();
      return { ...host.session, sessionId: "created", state: "ready" };
    });
    await act(async () => {
      expect(await result.current.ensureBrowserSession(null)).toBeNull();
    });
    expect(api.sessionConnect).toHaveBeenCalledTimes(1);
  });

  it("does not create a session for an incompatible draft runtime", async () => {
    const { result } = browserDraft();
    vi.mocked(api.agentRuntimesGet).mockResolvedValue({
      ...emptyAgentRuntimes(), desktopDefaultProfileId: "unknown",
    });
    await act(async () => {
      expect(await result.current.ensureBrowserSession(null)).toBeNull();
    });
    expect(api.sessionCreate).not.toHaveBeenCalled();
  });

  it("rejects a second connect claim for the same session", () => {
    const hostRef = { current: createSessionConnectHost() };
    const { result } = renderHook(() =>
      useSessionConnect({
        hostRef,
        liveMapEnabled: false,
        viewedSessionId: null,
      }),
    );
    expect(result.current.claimSessionConnection("s1")).toBe(true);
    expect(result.current.claimSessionConnection("s1")).toBe(false);
    result.current.releaseSessionConnection(["s1"]);
    expect(result.current.claimSessionConnection("s1")).toBe(true);
  });
});
