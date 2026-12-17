// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { RemoteConnect } from "./RemoteConnect";
import { RemoteTerminalPrompt } from "./RemoteTerminalPrompt";
import { connectionProfile, profiles, saveProfiles, visibleProfiles, rememberRemote } from "@/lib/remoteProfiles";

const host = vi.hoisted(() => ({
  invoke: vi.fn(),
  notice: async (_n: { id: string; chat: string }) => {},
}));
vi.mock("@/lib/api/host", () => ({
  isDesktopHost: () => true, invoke: host.invoke,
  listen: async (_event: string, cb: typeof host.notice) => { host.notice = cb; return () => {}; },
}));
vi.mock("@/lib/api/ssh", () => ({
  sshListHosts: async () => ({ hosts: [{ alias: "qa", hostname: "qa.example.org", user: "tester", identityFile: "/never/copy/me" }] }),
}));
vi.mock("@/lib/api/project", () => ({
  projectsList: async () => [
    { name: "Docs", sshAlias: "build", trusted: true },
    { name: "Untrusted", sshAlias: "deny", trusted: false },
    { name: "Local", trusted: true },
  ],
}));
const ssh = { kind: "ssh", host: "example.org", user: "dev", port: 22, name: "demo" } as const;
beforeEach(() => { localStorage.clear(); host.invoke.mockReset(); });
afterEach(cleanup);

it("starts with SSH port 22, accepts a selected key file and never stores credentials", async () => {
  const connect = vi.fn();
  host.invoke.mockResolvedValue("/home/demo/.ssh/id_ed25519");
  render(<RemoteConnect locale="en" connect={connect}/>);
  fireEvent.click(screen.getByText("Remote terminal"));
  expect((screen.getByLabelText("Port") as HTMLInputElement).value).toBe("22");
  fireEvent.change(screen.getByLabelText("Host"), { target: { value: ssh.host } });
  fireEvent.change(screen.getByLabelText("Username"), { target: { value: ssh.user } });
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: ssh.name } });
  fireEvent.change(screen.getByLabelText("Group"), { target: { value: "dev" } });
  fireEvent.click(screen.getByText("Private key file"));
  fireEvent.click(screen.getByText(/Browse/));
  await screen.findByDisplayValue("/home/demo/.ssh/id_ed25519");
  fireEvent.click(screen.getByText("Save"));
  fireEvent.click(screen.getByRole("button", { name: "Add to favorites" }));
  fireEvent.click(screen.getByText("Connect"));
  const expected = { ...ssh, keyPath: "/home/demo/.ssh/id_ed25519", group: "dev", favorite: true };
  expect(connect).toHaveBeenCalledWith(expected);
  expect(profiles()).toEqual([expected]);
  const dirty = { ...ssh, password: "bad", keyContents: "bad" };
  expect(connectionProfile(dirty)).toEqual(ssh);
});

it("imports trusted project aliases and config hosts without resolving key material", async () => {
  const connect = vi.fn();
  render(<RemoteConnect locale="en" connect={connect}/>);
  fireEvent.click(screen.getByText("Remote terminal"));
  fireEvent.click(screen.getByText(/SSH Config/));
  await screen.findByText(/qa.example.org/);
  expect(screen.queryByText(/Untrusted/)).toBeNull();
  fireEvent.click(screen.getByText(/Docs/));
  fireEvent.click(screen.getByText("Connect"));
  expect(connect).toHaveBeenCalledWith({
    kind: "ssh", name: "Docs", sshAlias: "build", host: "build", user: "", port: 0,
  });
});

it("keeps legacy JumpServer profiles, group filters and recent order across opens", () => {
  const old = { name: "gateway", host: "gateway.example.org", port: 2222, user: "a", legacyHostKey: true };
  saveProfiles([old, { ...ssh, group: "prod", favorite: true, lastUsed: 1 }]);
  expect(profiles()[0]).toEqual(old);
  rememberRemote(old);
  expect(visibleProfiles(profiles(), "recent", "")[0].name).toBe("gateway");
  expect(visibleProfiles(profiles(), "all", "prod").map(p=>p.name)).toEqual(["demo"]);
  expect(visibleProfiles(profiles(), "favorites", "").map(p=>p.name)).toEqual(["demo"]);
});

it("requires the foreground chat and a one-time UI decision before opening a saved profile", async () => {
  saveProfiles([ssh]);
  host.invoke.mockResolvedValue("demo");
  const add = vi.fn();
  render(<RemoteTerminalPrompt chat="a" locale="en" addTab={add}/>);
  await act(() => host.notice({chat:"b",id:"wrong"}));
  expect(host.invoke).not.toHaveBeenCalled();
  await act(() => host.notice({chat:"a",id:"one"}));
  expect(screen.getByText(/dev@example.org:22/)).toBeTruthy();
  expect(add).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText("Connect"));
  await waitFor(() => expect(add).toHaveBeenCalledWith(ssh,"a"));
  expect(host.invoke).toHaveBeenLastCalledWith("remote_terminal_request", {chat:"a",id:"one",consume:true});
});

it("does not follow an edited profile after the confirmation dialog opens", async () => {
  saveProfiles([ssh]);
  host.invoke.mockResolvedValue("demo");
  const add = vi.fn();
  render(<RemoteTerminalPrompt chat="a" locale="en" addTab={add}/>);
  await act(() => host.notice({chat:"a",id:"one"}));
  saveProfiles([{...ssh,host:"other.example.org"}]);
  await act(async () => { fireEvent.click(screen.getByText("Connect")); });
  expect(add).not.toHaveBeenCalled();
});
