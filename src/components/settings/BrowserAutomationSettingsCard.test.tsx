/** @vitest-environment jsdom */
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import "@/test/jsdomStubs";
import { BrowserAutomationSettingsCard } from "./BrowserAutomationSettingsCard";
import * as api from "@/lib/api";
import type { AppSettings } from "@/lib/api/settings";

vi.mock("@/lib/api", () => ({
  isTauri: () => true,
  settingsGet: vi.fn(),
  settingsSet: vi.fn(),
  browserAutomationReadiness: vi.fn(),
}));
vi.mock("@/providers/SettingsModelContext", () => ({
  useSettingsModel: () => ({ t: (key: string) => key, rowHighlight: () => "" }),
}));

describe("BrowserAutomationSettingsCard", () => {
  afterEach(() => { cleanup(); vi.resetAllMocks(); });

  it("defaults to local, preserves other settings and lets users manage site ceilings", async () => {
    let current = { browserAutomationEnabled: true, experimentalMemory: true } as AppSettings;
    vi.mocked(api.settingsGet).mockImplementation(async () => current);
    vi.mocked(api.settingsSet).mockImplementation(async (next) => {
      current = { ...current, ...next };
      return current;
    });
    render(<BrowserAutomationSettingsCard />);
    expect((await screen.findByText("settings.browserScopeLocal")).getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(screen.getByText("settings.browserScopeTrusted"));
    const pattern = "https://test.example.org";
    fireEvent.change(await screen.findByRole("textbox"), { target: { value: pattern } });
    fireEvent.click(screen.getByText("composer.add"));
    await screen.findByText(pattern);
    expect(current.browserAutomationPolicy).toEqual({ scope: "trusted", sites: [{ pattern, access: "read" }] });
    fireEvent.click(screen.getByRole("checkbox", { name: /test.example.org/ }));
    await waitFor(() => expect(screen.queryByText("side.browser.automation.readOnly")).toBeNull());
    expect(current.browserAutomationPolicy?.sites[0].access).toBe("interact");
    fireEvent.click(screen.getByText("project.remove"));
    await waitFor(() => expect(screen.queryByText(pattern)).toBeNull());
    expect(current).toMatchObject({ experimentalMemory: true, browserAutomationPolicy: { sites: [] } });
  });
});
