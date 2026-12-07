/** @vitest-environment jsdom */
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import "@/test/jsdomStubs";
import { createT } from "@/i18n";
import type { FleetTask } from "@/lib/api/fleet";
import { FleetBoard } from "./FleetBoard";
import { FleetConversation } from "./FleetConversation";
import { preferredAgent } from "./pickAgent";

afterEach(() => {
  cleanup();
});

const tr = createT("zh");

describe("FleetBoard", () => {
  it("shows the task preview and hides step text until a trace is open", () => {
    render(
      <FleetBoard
        tr={(key) => tr(key)}
        status={{
          enabled: true,
          savedBind: "127.0.0.1:24720",
          listening: true,
          tokenLast4: "abcd",
          machines: [{ agentId: "box", online: true, local: false }],
        }}
        tasks={[
          {
            id: "t1",
            agentId: "box",
            cwd: "/data/proj",
            preview: "ship the note",
            status: "running",
            createdAtMs: 1,
            sessionId: "",
            unreachable: false,
          },
        ]}
        trace={null}
        agentId="box"
        cwd="/data/proj"
        prompt=""
        models={[]}
        modelId=""
        modelsBusy={false}
        busy={false}
        onAgentId={() => {}}
        onCwd={() => {}}
        onPrompt={() => {}}
        onModelId={() => {}}
        onRefreshModels={() => {}}
        onDispatch={() => {}}
        onCancel={() => {}}
        onOpen={() => {}}
        onCloseTrace={() => {}}
      />,
    );
    expect(screen.getByText("ship the note")).toBeTruthy();
    expect(screen.queryByText("secret-step-body")).toBeNull();
    expect(screen.getByText(tr("fleet.cwdHint"))).toBeTruthy();
  });

  it("shows bind failure and an empty remote roster", () => {
    render(
      <FleetBoard
        tr={(key) => tr(key)}
        status={{
          enabled: true,
          savedBind: "10.0.0.8:24720",
          listening: false,
          listenError: "address in use",
          tokenLast4: "",
          machines: [{ agentId: "local", online: true, local: true }],
        }}
        tasks={[]}
        trace={null}
        agentId="local"
        cwd=""
        prompt=""
        models={[]}
        modelId=""
        modelsBusy={false}
        busy={false}
        onAgentId={() => {}}
        onCwd={() => {}}
        onPrompt={() => {}}
        onModelId={() => {}}
        onRefreshModels={() => {}}
        onDispatch={() => {}}
        onCancel={() => {}}
        onOpen={() => {}}
        onCloseTrace={() => {}}
      />,
    );
    expect(screen.getAllByText(tr("fleet.bindError")).length).toBeGreaterThan(0);
    expect(screen.getByText(tr("fleet.machinesEmpty"))).toBeTruthy();
  });

  it("selects a remote row and the local row for the dispatch form", () => {
    const onAgentId = vi.fn();
    render(
      <FleetBoard
        tr={tr}
        status={{
          enabled: true,
          savedBind: "127.0.0.1:24720",
          listening: true,
          tokenLast4: "abcd",
          machines: [
            { agentId: "local", online: true, local: true },
            { agentId: "worker-2", online: true, local: false },
          ],
        }}
        tasks={[]}
        trace={null}
        agentId="local"
        cwd=""
        prompt=""
        models={[]}
        modelId=""
        modelsBusy={false}
        busy={false}
        onAgentId={onAgentId}
        onCwd={() => {}}
        onPrompt={() => {}}
        onModelId={() => {}}
        onRefreshModels={() => {}}
        onDispatch={() => {}}
        onCancel={() => {}}
        onOpen={() => {}}
        onCloseTrace={() => {}}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /^worker-2/ }));
    expect(onAgentId).toHaveBeenCalledWith("worker-2");
    expect(
      screen.queryByRole("button", { name: tr("fleet.removeMachine", { agent: "local" }) }),
    ).toBeNull();
    fireEvent.click(
      screen.getByRole("button", { name: tr("fleet.removeMachine", { agent: "worker-2" }) }),
    );
    expect(screen.getByRole("dialog", { name: tr("fleet.removeTitle") })).toBeTruthy();
    expect(onAgentId).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: /本机/ }));
    expect(onAgentId).toHaveBeenCalledWith("local");
  });

  it("marks a queued task that is waiting on the same machine", () => {
    render(
      <FleetBoard
        tr={tr}
        status={idleStatus}
        tasks={[
          task({ id: "run", status: "running", preview: "current" }),
          task({ id: "wait", status: "queued", preview: "later" }),
        ]}
        trace={null}
        agentId="worker-2"
        cwd=""
        prompt=""
        models={[]}
        modelId=""
        modelsBusy={false}
        busy={false}
        onAgentId={() => {}}
        onCwd={() => {}}
        onPrompt={() => {}}
        onModelId={() => {}}
        onRefreshModels={() => {}}
        onDispatch={() => {}}
        onCancel={() => {}}
        onOpen={() => {}}
        onCloseTrace={() => {}}
      />,
    );
    expect(screen.getByText(tr("fleet.waiting"))).toBeTruthy();
  });

  it("names the original task on an automatic retry", () => {
    render(
      <FleetBoard
        tr={tr}
        status={idleStatus}
        tasks={[
          task({ id: "old", status: "failed", preview: "ship the note", failureReason: "runtime_offline" }),
          task({ id: "retry-1", status: "queued", preview: "again", retryOf: "old" }),
        ]}
        trace={null}
        agentId="worker-2"
        cwd=""
        prompt=""
        models={[]}
        modelId=""
        modelsBusy={false}
        busy={false}
        onAgentId={() => {}}
        onCwd={() => {}}
        onPrompt={() => {}}
        onModelId={() => {}}
        onRefreshModels={() => {}}
        onDispatch={() => {}}
        onCancel={() => {}}
        onOpen={() => {}}
        onCloseTrace={() => {}}
      />,
    );
    expect(screen.getByText("重试 ship the note")).toBeTruthy();
    expect(screen.getByText(tr("fleet.reason.offline"))).toBeTruthy();
  });

  it("lists models and refreshes them from the dispatch form", () => {
    const onRefreshModels = vi.fn();
    const onModelId = vi.fn();
    render(
      <FleetBoard
        tr={tr}
        status={idleStatus}
        tasks={[task({ id: "done", status: "completed", preview: "ship", model: "grok-4.7" })]}
        trace={null}
        agentId="worker-2"
        cwd=""
        prompt=""
        models={[{ id: "grok-4.7", name: "Grok 4.7" }]}
        modelId="grok-4.7"
        modelsBusy={false}
        busy={false}
        onAgentId={() => {}}
        onCwd={() => {}}
        onPrompt={() => {}}
        onModelId={onModelId}
        onRefreshModels={onRefreshModels}
        onDispatch={() => {}}
        onCancel={() => {}}
        onOpen={() => {}}
        onCloseTrace={() => {}}
      />,
    );
    expect(screen.getByRole("button", { name: tr("fleet.model") })).toBeTruthy();
    expect(screen.getAllByText("Grok 4.7").length).toBeGreaterThan(0);
    expect(screen.getByText("grok-4.7")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: tr("fleet.modelRefresh") }));
    expect(onRefreshModels).toHaveBeenCalledOnce();
  });

  it("shows a user bubble, assistant markdown, and the waiting line", () => {
    render(
      <FleetConversation
        tr={tr}
        locale="zh"
        trace={{
          id: "c1",
          agentId: "worker-2",
          cwd: "/data/proj",
          model: "",
          remoteSessionId: "sess",
          sessionStale: false,
          title: "hello",
          status: "running",
          online: true,
          waiting: true,
          entries: [
            { turnId: "t1", role: "user", text: "hello remote" },
            {
              turnId: "t1",
              role: "assistant",
              step: {
                kind: "message",
                text: "reply **ready**",
              },
            },
          ],
          liveSteps: [],
        }}
        draftCwd=""
        models={[]}
        modelId=""
        modelsBusy={false}
        modelsFromWorker={false}
        busy={false}
        onDraftCwd={() => {}}
        onOpenCwd={() => {}}
        onModelId={() => {}}
        onRefreshModels={() => {}}
        prompt=""
        onPrompt={() => {}}
        onSend={() => {}}
        onClose={() => {}}
      />,
    );
    const user = screen.getByText("hello remote");
    expect(user.className).toContain("user-msg-body__text");
    expect(user.closest(".lobe-chat-bubble")).toBeTruthy();
    expect(screen.getByText("ready").tagName).toBe("STRONG");
    expect(screen.getByText(tr("fleet.waiting"))).toBeTruthy();
  });

  it("hides the composer when a saved conversation is offline", () => {
    render(
      <FleetConversation
        tr={tr}
        locale="zh"
        readOnly
        trace={{
          id: "c1",
          agentId: "worker-2",
          cwd: "/data/proj",
          model: "",
          remoteSessionId: "sess",
          sessionStale: true,
          title: "hello",
          status: "offline",
          online: false,
          waiting: false,
          entries: [{ turnId: "t1", role: "user", text: "hello remote" }],
          liveSteps: [],
        }}
        draftCwd=""
        models={[]}
        modelId=""
        modelsBusy={false}
        modelsFromWorker={false}
        busy={false}
        onDraftCwd={() => {}}
        onOpenCwd={() => {}}
        onModelId={() => {}}
        onRefreshModels={() => {}}
        prompt="next"
        onPrompt={() => {}}
        onSend={() => {}}
        onClose={() => {}}
      />,
    );
    expect(screen.getByText(tr("fleet.offlineHistory"))).toBeTruthy();
    expect(screen.getByText("hello remote")).toBeTruthy();
    expect(screen.queryByRole("button", { name: tr("fleet.send") })).toBeNull();
    expect(screen.queryByText(tr("fleet.autoApprove"))).toBeNull();
    expect(screen.queryByText(tr("fleet.sessionStale"))).toBeNull();
  });
});

const idleStatus = {
  enabled: true,
  savedBind: "127.0.0.1:24720",
  listening: true,
  tokenLast4: "abcd",
  machines: [{ agentId: "worker-2", online: true, local: false }],
};

function task(partial: Partial<FleetTask> & Pick<FleetTask, "id" | "status" | "preview">): FleetTask {
  return {
    agentId: "worker-2",
    cwd: "/data/proj",
    createdAtMs: 1,
    sessionId: "",
    unreachable: false,
    ...partial,
  };
}

describe("preferredAgent", () => {
  const remote = { agentId: "worker-2", online: true, local: false };

  it("replaces the untouched local default with an online remote", () => {
    expect(preferredAgent([remote], "local", false)).toBe("worker-2");
    expect(preferredAgent([remote], "local", true)).toBeNull();
    expect(preferredAgent([remote], "worker-1", false)).toBeNull();
  });
});
