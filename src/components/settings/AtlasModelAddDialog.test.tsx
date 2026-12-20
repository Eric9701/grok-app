/** @vitest-environment jsdom */
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import "@/test/jsdomStubs";
import * as api from "@/lib/api";
import { AtlasModelAddDialog } from "./AtlasModelAddDialog";

vi.mock("@/lib/api", () => ({
  providersAtlasModelGet: vi.fn(),
  providersAtlasModelRevealKey: vi.fn(),
  providersAtlasModelAdd: vi.fn(),
  providersAtlasModelUpdate: vi.fn(),
  providersAtlasModelDelete: vi.fn(),
  modelsListAvailable: vi.fn(),
}));

const editView = {
  id: "arch-kimi-new",
  model: "kimi-for-coding",
  name: "Kimi",
  description: "",
  baseUrl: "https://api.kimi.com/coding/v1",
  apiBackend: "messages",
  contextWindow: 200000,
  hasApiKey: true,
  supportsVision: true,
};

function keyInput(): HTMLInputElement {
  const el = document.querySelector<HTMLInputElement>(".prov-key-row input");
  if (!el) throw new Error("API key input not rendered");
  return el;
}

function renderDialog(props: Partial<Parameters<typeof AtlasModelAddDialog>[0]> = {}) {
  return render(
    <AtlasModelAddDialog
      open
      mode="edit"
      editId="arch-kimi-new"
      onClose={vi.fn()}
      t={(key) => key}
      showToast={vi.fn()}
      {...props}
    />,
  );
}

describe("AtlasModelAddDialog API key reveal", () => {
  afterEach(() => {
    cleanup();
    vi.resetAllMocks();
  });

  it("loads the stored plaintext on first Show click in edit mode and caches it on re-show", async () => {
    vi.mocked(api.providersAtlasModelGet).mockResolvedValue(editView);
    vi.mocked(api.providersAtlasModelRevealKey).mockResolvedValue("sk-plain-secret");
    renderDialog();

    await waitFor(() => expect(api.providersAtlasModelGet).toHaveBeenCalledWith("arch-kimi-new"));
    const input = keyInput();
    expect(input.type).toBe("password");
    expect(input.value).toBe("");
    expect(api.providersAtlasModelRevealKey).not.toHaveBeenCalled();

    fireEvent.click(screen.getByText("prov.keyShow"));
    await waitFor(() => expect(input.value).toBe("sk-plain-secret"));
    expect(input.type).toBe("text");
    expect(api.providersAtlasModelRevealKey).toHaveBeenCalledTimes(1);
    expect(api.providersAtlasModelRevealKey).toHaveBeenCalledWith("arch-kimi-new");

    fireEvent.click(screen.getByText("prov.keyHide"));
    expect(input.type).toBe("password");
    expect(input.value).toBe("sk-plain-secret");

    fireEvent.click(screen.getByText("prov.keyShow"));
    expect(input.type).toBe("text");
    expect(api.providersAtlasModelRevealKey).toHaveBeenCalledTimes(1);
  });

  it("keeps an unsaved draft when Show is clicked", async () => {
    vi.mocked(api.providersAtlasModelGet).mockResolvedValue(editView);
    renderDialog();

    await waitFor(() => expect(api.providersAtlasModelGet).toHaveBeenCalled());
    const input = keyInput();
    fireEvent.change(input, { target: { value: "sk-draft" } });
    fireEvent.click(screen.getByText("prov.keyShow"));

    expect(input.type).toBe("text");
    expect(input.value).toBe("sk-draft");
    expect(api.providersAtlasModelRevealKey).not.toHaveBeenCalled();
  });

  it("only toggles visibility in add mode", () => {
    renderDialog({ mode: "add", editId: undefined });
    const input = keyInput();
    fireEvent.change(input, { target: { value: "sk-new" } });
    fireEvent.click(screen.getByText("prov.keyShow"));

    expect(input.type).toBe("text");
    expect(input.value).toBe("sk-new");
    expect(api.providersAtlasModelGet).not.toHaveBeenCalled();
    expect(api.providersAtlasModelRevealKey).not.toHaveBeenCalled();
  });

  it("shows the managed error and stays masked when reveal is refused", async () => {
    vi.mocked(api.providersAtlasModelGet).mockResolvedValue(editView);
    vi.mocked(api.providersAtlasModelRevealKey).mockRejectedValue("managed");
    renderDialog();

    await waitFor(() => expect(api.providersAtlasModelGet).toHaveBeenCalled());
    fireEvent.click(screen.getByText("prov.keyShow"));

    expect((await screen.findByRole("alert")).textContent).toContain(
      "settings.availableModelsAddErr.managed",
    );
    expect(keyInput().type).toBe("password");
    expect(keyInput().value).toBe("");
  });

  it("drops a stale reveal response after switching to another model", async () => {
    vi.mocked(api.providersAtlasModelGet).mockImplementation(async (id) => ({
      ...editView,
      id,
    }));
    let resolveReveal: (value: string) => void = () => {};
    vi.mocked(api.providersAtlasModelRevealKey).mockImplementation(
      () => new Promise<string>((resolve) => { resolveReveal = resolve; }),
    );
    const view = renderDialog();

    await waitFor(() => expect(api.providersAtlasModelGet).toHaveBeenCalledWith("arch-kimi-new"));
    fireEvent.click(screen.getByText("prov.keyShow"));
    expect(api.providersAtlasModelRevealKey).toHaveBeenCalledTimes(1);

    view.rerender(
      <AtlasModelAddDialog
        open
        mode="edit"
        editId="arch-other"
        onClose={vi.fn()}
        t={(key) => key}
        showToast={vi.fn()}
      />,
    );
    await waitFor(() => expect(api.providersAtlasModelGet).toHaveBeenCalledWith("arch-other"));
    resolveReveal("sk-stale");
    await waitFor(() => expect(screen.getByDisplayValue("arch-other")).toBeTruthy());
    expect(keyInput().value).toBe("");
    expect(keyInput().type).toBe("password");
  });
});
