// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, act } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { useBottomTerminal } from "@/hooks/useBottomTerminal";
import { BottomTerminal } from "./BottomTerminal";

const host = vi.hoisted(() => ({
  kill: vi.fn(),
  closed: (_chat: string) => {},
}));
vi.mock("@/lib/api/host", () => ({
  isDesktopHost: () => true,
  listen: async (_event: string, cb: typeof host.closed) => {
    host.closed = cb;
    return () => {};
  },
}));
vi.mock("@/lib/terminalPtySession", () => ({ killTerminalPtySessions: host.kill }));
vi.mock("./JumpTerminal", () => ({
  JumpConnect: ({ connect }: { connect: (p: object) => void }) =>
    <button onClick={() => connect({ name: "server", host: "gateway", user: "demo", port: 2222 })}>connect</button>,
}));
vi.mock("@/components/side-workbench/TerminalTab", () => ({
  TerminalTab: ({ chatId, tabId, active }: { chatId?: string; tabId: string; active: boolean }) =>
    <input data-testid={chatId || tabId} data-active={String(active)} />,
}));

function Panel({ project, chat }: { project: string; chat: string | null }) {
  const t = useBottomTerminal(project, chat);
  return <>
    <button onClick={t.toggle}>toggle</button>
    <button onClick={t.closeAllTabs}>close-all</button>
    <BottomTerminal locale="en" chatId={chat} state={t.state} parkedTabs={t.parkedTabs}
      onAddTab={t.addTab} onCloseTab={t.closeTab} onActivateTab={t.activateTab}
      onCloseAllTabs={t.closeAllTabs} onClosePanel={t.closePanel} onHeightChange={t.setHeight} />
  </>;
}

afterEach(() => { cleanup(); host.kill.mockClear(); });

it("keeps the exact terminal host and its contents across chat and project changes", () => {
  const { rerender } = render(<Panel project="p" chat="a" />);
  fireEvent.click(screen.getByText("toggle"));
  fireEvent.click(screen.getByText("connect"));
  const a = screen.getByTestId("a") as HTMLInputElement;
  const id = a.parentElement!.getAttribute("data-bt-tab-id")!;
  a.value = "scrollback";
  rerender(<Panel project="p" chat="b" />);
  expect(a.parentElement!.hidden).toBe(true);
  expect(screen.queryByText("server")).toBeNull();
  fireEvent.click(screen.getByText("connect"));
  const b = screen.getByTestId("b");
  rerender(<Panel project="q" chat={null} />);
  expect(b.parentElement!.hidden).toBe(true);
  expect(screen.queryByText("server")).toBeNull();
  fireEvent.click(screen.getByText("toggle"));
  fireEvent.click(screen.getByText("close-all"));
  rerender(<Panel project="p" chat="a" />);
  expect(screen.getByTestId("a")).toBe(a);
  expect(a.value).toBe("scrollback");
  expect(a.parentElement!.hidden).toBe(false);
  expect(b.parentElement!.hidden).toBe(true);
  expect(host.kill.mock.calls.flat(2)).not.toContain(id);
  act(() => host.closed("b"));
  expect(screen.queryByTestId("b")).toBeNull();
  expect(screen.getByTestId("a")).toBe(a);
  fireEvent.click(screen.getByText("close-all"));
  expect(host.kill.mock.calls.flat(2)).toContain(id);
  expect(screen.queryByTestId("a")).toBeNull();
});

it("restores the selected tab, respects a closed panel and removes a deleted chat", () => {
  const { rerender } = render(<Panel project="p" chat="a" />);
  fireEvent.click(screen.getByText("toggle"));
  fireEvent.click(screen.getByText("connect"));
  fireEvent.click(screen.getByText("connect"));
  const [first, second] = screen.getAllByTestId("a");
  fireEvent.click(screen.getAllByText("server")[0]);
  fireEvent.click(screen.getByText("toggle"));
  rerender(<Panel project="q" chat="b" />);
  rerender(<Panel project="p" chat="a" />);
  expect(first.parentElement!.hidden).toBe(true);
  fireEvent.click(screen.getByText("toggle"));
  expect(first.parentElement!.hidden).toBe(false);
  expect(second.parentElement!.hidden).toBe(true);
  act(() => host.closed("a"));
  expect(screen.queryAllByTestId("a")).toHaveLength(0);
});
