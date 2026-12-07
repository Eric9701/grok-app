/** @vitest-environment jsdom */
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { GlassModal } from "./GlassModal";

afterEach(() => cleanup());

describe("GlassModal maximize", () => {
  it("grows to the window and restores", () => {
    render(
      <GlassModal
        open
        title="T-9"
        onClose={() => {}}
        maximizable
        maximizeLabel="Maximize"
        restoreLabel="Restore"
      >
        <p>body</p>
      </GlassModal>,
    );
    const dialog = screen.getByRole("dialog");
    expect(dialog.className).not.toContain("glass-modal--max");
    fireEvent.click(screen.getByRole("button", { name: "Maximize" }));
    expect(dialog.className).toContain("glass-modal--max");
    expect(
      screen.getByRole("button", { name: "Restore" }).getAttribute("aria-pressed"),
    ).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "Restore" }));
    expect(dialog.className).not.toContain("glass-modal--max");
  });

  it("toggles when the title bar is double-clicked", () => {
    render(
      <GlassModal
        open
        title="T-9"
        onClose={() => {}}
        maximizable
        maximizeLabel="Maximize"
        restoreLabel="Restore"
      >
        <p>body</p>
      </GlassModal>,
    );
    fireEvent.doubleClick(screen.getByRole("heading", { name: "T-9" }));
    expect(screen.getByRole("dialog").className).toContain("glass-modal--max");
  });
});
