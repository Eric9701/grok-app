// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { SftpPanel } from "./SftpPanel";
import { routeSftpDrop } from "@/lib/fileDrop";

const host = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@/lib/api/host", () => host);

afterEach(() => {
  cleanup();
  host.invoke.mockReset();
});

async function open(batch: object[] = []) {
  host.invoke.mockImplementation(async (_cmd, { request: r }) => {
    if (r.action === "open") return { dir: "/demo" };
    if (r.action === "local") return { dir: "/src", entries: [{ name: "build.zip", dir: false, size: 100 }] };
    if (r.action === "run" && r.op.action === "list") return { dir: "/demo", entries: [] };
    if (r.action === "run" || r.action === "approve") return { sha256: "verified" };
    if (r.action === "poll")
      return {
        eligible: true,
        shares: ["e90", "e91"].map((asset) => ({ shareId: asset, asset, dir: "/" + asset, mode: "relaxed" })),
        pending: batch[0],
        batch,
      };
    return null;
  });
  render(<SftpPanel chat="chat" locale="en" sid="t" gateway="MY" open onClose={vi.fn()} onBadge={vi.fn()} />);
  fireEvent.click(screen.getByText("Connect"));
  await screen.findByText("build.zip");
}
const uploads = () => host.invoke.mock.calls.filter(([, r]) => r.request.op?.action === "upload");
it("shows both paths before dispatch and does not inherit shell approval", async () => {
  await open();
  fireEvent.click(screen.getByText("build.zip"));
  fireEvent.click(screen.getByText("Upload →"));
  expect(screen.getByText("/src/build.zip → /demo/build.zip")).toBeTruthy();
  expect(uploads()).toHaveLength(0);
  fireEvent.click(screen.getByText("Confirm"));
  await screen.findByText("SHA-256 verified");
  expect(uploads()).toHaveLength(1);
  expect(uploads()[0][1].request).toMatchObject({
    sid: "t",
    chat: "chat",
    local: "/src",
    overwrite: false,
    op: { dir: "/demo", name: "build.zip", action: "upload" },
  });
});
it("routes OS drops to a review instead of the composer and supports cancelling", async () => {
  expect(routeSftpDrop(["/src/build.zip"])).toBe(false);
  await open();
  fireEvent(document, new CustomEvent("atlas-sftp-drop", { detail: ["/src/build.zip"] }));
  expect(screen.getByText("/src/build.zip → /demo/build.zip")).toBeTruthy();
  fireEvent.click(screen.getByText("Cancel"));
  expect(uploads()).toHaveLength(0);
  expect(routeSftpDrop([])).toBe(true);
});

it("requires a selected source and shows every destination before batch approval", async () => {
  await open(
    ["e90", "e91"].map((asset) => ({
      jobId: "job-" + asset,
      shareId: asset,
      dir: "/" + asset,
      name: "build.zip",
      action: "upload",
      auto: false,
    })),
  );
  const batch = await screen.findByText("Upload × 2…");
  expect((batch as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByText("build.zip"));
  fireEvent.click(batch);
  expect(screen.getByText("e90 · /src/build.zip → /e90/build.zip")).toBeTruthy();
  expect(screen.getByText("e91 · /src/build.zip → /e91/build.zip")).toBeTruthy();
  expect(uploads()).toHaveLength(0);
  fireEvent.click(screen.getByText("Allow once"));
  await waitFor(() => expect(uploads().map(([, r]) => r.request.id)).toEqual(["job-e90", "job-e91"]));
});
