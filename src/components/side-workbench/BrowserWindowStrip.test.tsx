// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import "@/test/jsdomStubs";
import { BrowserWindowStrip, useWindowList } from "./BrowserWindowStrip";
import { PopupControls } from "./PopupControls";

const mocks = vi.hoisted(() => ({invoke: vi.fn(), list: vi.fn()}));
vi.mock("@/lib/api/host", async (original) => ({
  ...await original<typeof import("@/lib/api/host")>(), invoke: mocks.invoke,
  isTauri: () => true, listen: async () => () => {},
}));
vi.mock("@/lib/api/browserAutomation", () => ({browserAutomationWindows: mocks.list}));

afterEach(() => { cleanup(); vi.clearAllMocks(); });

function Panel() {
  const windows = useWindowList("root", true);
  return <BrowserWindowStrip locale="en" windows={windows}/>;
}

it("shows the active target and routes focus, close and revoke only through the host", async () => {
  const rows = [
    {tabId:"root",windowId:"v1",active:false,mode:"trusted"},
    {tabId:"native_1",windowId:"v2",active:true,mode:"trusted",origin:"https://example.org"},
  ];
  mocks.list.mockResolvedValue(rows);
  render(<Panel/>);
  const popup = await screen.findByRole("button",{name:/v2/});
  expect(popup.getAttribute("aria-pressed")).toBe("true");
  fireEvent.click(screen.getAllByRole("button",{name:/Switch to/})[0]);
  expect(mocks.list).toHaveBeenCalledWith("root","root","focus");
  fireEvent.click(screen.getByRole("button",{name:"Revoke all"}));
  expect(mocks.list).toHaveBeenCalledWith("root","root","revoke");
  mocks.list.mockResolvedValue([rows[0]]);
  fireEvent.click(screen.getByRole("button",{name:"Close"}));
  expect(mocks.list).toHaveBeenCalledWith("root","native_1","close");
  await waitFor(() => expect(screen.queryByRole("group")).toBeNull());
});

it("the independent toolbar can pause and revoke but cannot grant itself access", async () => {
  mocks.invoke.mockResolvedValue({mode:"trusted",pause:true,takeover:true});
  render(<PopupControls />);
  const pause = await screen.findByRole("button",{name:"Pause"});
  expect(screen.queryByRole("button",{name:/Allow this chat/})).toBeNull();
  mocks.invoke.mockResolvedValue({mode:"paused",pause:false,takeover:true});
  fireEvent.click(pause);
  await screen.findByText("Paused");
  expect(mocks.invoke).toHaveBeenCalledWith("browser_popup_control",{op:"pause"});
  mocks.invoke.mockResolvedValue({mode:"manual",pause:false,takeover:false});
  fireEvent.click(screen.getByRole("button",{name:"Take over"}));
  await screen.findByText("Browsing only");
  expect(mocks.invoke).toHaveBeenCalledWith("browser_popup_control",{op:"takeover"});
});
