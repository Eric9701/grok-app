/** @vitest-environment jsdom */
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import "@/test/jsdomStubs";
import { createT } from "@/i18n";
import * as api from "@/lib/api";
import type { FleetConversation, FleetMachine } from "@/lib/api/fleet";
import { takeFleetNav } from "./fleetSessionNav";
import { FleetSessionRail, groupRows } from "./FleetSessionRail";

const featureState = vi.hoisted(() => ({ fleet: true }));

vi.mock("@/lib/featureMask", () => ({
  useFeatureMask: () => ({
    ready: true,
    mask: featureState.fleet ? 1 : 0,
    fleet: featureState.fleet,
    wiki: false,
    remote: false,
    agentCli: false,
    database: false,
    issues: false,
  }),
}));

vi.mock("@/lib/api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/api")>();
  return {
    ...actual,
    isTauri: () => true,
    fleetStatus: vi.fn(),
    fleetConversations: vi.fn(),
  };
});

const tr = createT("zh");

afterEach(() => {
  cleanup();
  featureState.fleet = true;
  takeFleetNav();
  window.location.hash = "";
  vi.mocked(api.fleetStatus).mockClear();
  vi.mocked(api.fleetConversations).mockClear();
});

describe("groupRows", () => {
  const local: FleetMachine = { agentId: "local", online: true, local: true };
  const online: FleetMachine = {
    agentId: "worker-1",
    online: true,
    local: false,
    address: "10.1.2.3",
  };
  const offline: FleetMachine = { agentId: "worker-2", online: false, local: false };

  it("keeps online machines, hides offline machines with no history, and sorts conversations", () => {
    const rows = groupRows(
      [local, offline, online],
      [
        conversation({ id: "older", agentId: "worker-1", updatedAtMs: 1 }),
        conversation({ id: "newer", agentId: "worker-1", updatedAtMs: 5 }),
        conversation({ id: "gone", agentId: "worker-9", updatedAtMs: 3 }),
      ],
    );
    expect(rows.map((row) => row.agentId)).toEqual(["worker-1", "worker-9"]);
    expect(rows[0]?.online).toBe(true);
    expect(rows[0]?.address).toBe("10.1.2.3");
    expect(rows[1]?.address).toBe("");
    expect(rows[0]?.conversations.map((item) => item.id)).toEqual(["newer", "older"]);
    expect(rows[1]?.online).toBe(false);
  });
});

describe("FleetSessionRail", () => {
  it("stays hidden when fleet permission is off and does not read the list", async () => {
    featureState.fleet = false;
    vi.mocked(api.fleetConversations).mockResolvedValue([
      conversation({ id: "c1", agentId: "worker-1", title: "hello" }),
    ]);
    render(<FleetSessionRail locale="zh" />);
    await Promise.resolve();
    expect(screen.queryByText(tr("fleet.sidebarSessions"))).toBeNull();
    expect(screen.queryByText("hello")).toBeNull();
    expect(api.fleetStatus).not.toHaveBeenCalled();
    expect(api.fleetConversations).not.toHaveBeenCalled();
  });

  it("offers a new conversation only for an online machine and opens history", async () => {
    vi.mocked(api.fleetStatus).mockResolvedValue({
      enabled: true,
      savedBind: "127.0.0.1:24720",
      listening: true,
      tokenLast4: "abcd",
      machines: [
        { agentId: "local", online: true, local: true },
        { agentId: "worker-1", online: true, local: false },
        { agentId: "worker-2", online: false, local: false },
        { agentId: "worker-3", online: false, local: false },
      ],
    });
    vi.mocked(api.fleetConversations).mockResolvedValue([
      conversation({ id: "c1", agentId: "worker-1", title: "hello" }),
      conversation({ id: "c0", agentId: "worker-2", title: "old" }),
    ]);
    render(<FleetSessionRail locale="zh" />);
    expect(await screen.findByText("hello")).toBeTruthy();
    expect(screen.getByText("old")).toBeTruthy();
    expect(screen.queryByText("worker-3")).toBeNull();
    expect(screen.queryByText("local")).toBeNull();
    expect(screen.getAllByRole("button", { name: tr("fleet.newConversation") })).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: tr("fleet.newConversation") }));
    expect(takeFleetNav()).toEqual({ kind: "new", agentId: "worker-1" });
    fireEvent.click(screen.getByRole("button", { name: "old" }));
    expect(takeFleetNav()).toEqual({ kind: "open", id: "c0" });
  });
});

function conversation(
  partial: Partial<FleetConversation> & Pick<FleetConversation, "id" | "agentId">,
): FleetConversation {
  return {
    cwd: "/data/proj",
    model: "",
    remoteSessionId: "",
    sessionStale: false,
    title: "",
    status: "idle",
    createdAtMs: 1,
    updatedAtMs: 1,
    ...partial,
  };
}
