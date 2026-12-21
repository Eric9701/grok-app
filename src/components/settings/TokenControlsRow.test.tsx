/** @vitest-environment jsdom */
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import "@/test/jsdomStubs";
import * as api from "@/lib/api";
import { TokenControlsRow } from "./TokenControlsRow";

vi.mock("@/lib/api", () => ({
  settingsGet: vi.fn(),
  settingsSet: vi.fn(),
  activeTokenControls: vi.fn(),
}));
vi.mock("@/providers/SettingsModelContext", () => ({
  useSettingsModel: () => ({ t: (key: string) => key, rowHighlight: () => "" }),
}));

describe("TokenControlsRow", () => {
  afterEach(() => { cleanup(); vi.resetAllMocks(); });

  it("saves only requested changes and leaves unconfirmed connections unknown", async () => {
    let current = { maxAgentTurns: 7 } as api.AppSettings;
    vi.mocked(api.settingsGet).mockImplementation(async () => current);
    vi.mocked(api.settingsSet).mockImplementation(async next => {
      current = { ...current, ...next };
      return current;
    });
    vi.mocked(api.activeTokenControls).mockResolvedValue(null);
    render(<TokenControlsRow />);
    const summary = screen.getByRole("checkbox", { name: "settings.skipSummary" });
    await waitFor(() => expect(summary.hasAttribute("disabled")).toBe(false));
    expect(summary.getAttribute("aria-checked")).toBe("true");
    fireEvent.change(screen.getByLabelText("settings.compactPercent"), { target: { value: "60" } });
    fireEvent.change(screen.getByLabelText("settings.mcpBytes"), { target: { value: "12000" } });
    expect(api.settingsSet).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText("common.save"));
    await waitFor(() => expect(current.tokenControls).toEqual({
      suppressTurnSummary: true, suppressTitleRefresh: false,
      autoCompactPercent: 60, mcpOutputBytes: 12000,
    }));
    expect(current.maxAgentTurns).toBe(7);
    expect(screen.getByRole("status").textContent).toBe("settings.tokenUnknown");
    fireEvent.click(screen.getByText("settings.tokenInherit"));
    fireEvent.click(screen.getByText("common.save"));
    await waitFor(() => expect(current.tokenControls?.autoCompactPercent).toBeNull());
    expect(current.tokenControls?.mcpOutputBytes).toBeNull();
    expect(current.tokenControls?.suppressTurnSummary).toBe(false);
  });

  it("offers an explicit upgrade and preserves the other saved controls", async () => {
    const old = { suppressTurnSummary: false, suppressTitleRefresh: true,
      autoCompactPercent: 55, mcpOutputBytes: 8192 };
    vi.mocked(api.settingsGet).mockResolvedValue({ tokenControls: old } as api.AppSettings);
    vi.mocked(api.activeTokenControls).mockResolvedValue(null);
    vi.mocked(api.settingsSet).mockImplementation(async next => next as unknown as api.AppSettings);
    render(<TokenControlsRow />);
    const upgrade = await screen.findByText("settings.tokenSkipRecommended");
    expect(api.settingsSet).not.toHaveBeenCalled();
    fireEvent.click(upgrade);
    await waitFor(() => expect(api.settingsSet).toHaveBeenCalledWith({
      tokenControls: { ...old, suppressTurnSummary: true },
    }));
    await waitFor(() => expect(screen.queryByText("settings.tokenSkipRecommended")).toBeNull());
  });

  it("keeps edits after a save failure and reads the active session independently", async () => {
    vi.mocked(api.settingsGet).mockResolvedValue({} as api.AppSettings);
    vi.mocked(api.activeTokenControls).mockResolvedValue({
      version: 1, maxTurns: 2, turnSummary: true, titleRefresh: true,
    });
    vi.mocked(api.settingsSet).mockRejectedValue(new Error("read-only"));
    render(<TokenControlsRow />);
    await screen.findByText("settings.tokenLive");
    const title = screen.getByRole("checkbox", { name: "settings.skipTitle" });
    fireEvent.click(title);
    fireEvent.click(screen.getByText("common.save"));
    await screen.findByRole("alert");
    expect(title.getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText("common.save").hasAttribute("disabled")).toBe(false);
  });
});
