/**
 * @vitest-environment jsdom
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import "@/test/jsdomStubs";
import { CodePreview } from "./CodePreview";
import { CODE_PREVIEW_VIRTUALIZE_THRESHOLD } from "@/lib/codePreviewWindow";

afterEach(cleanup);

describe("CodePreview", () => {
  it("shows a native horizontal scrollbar for wide tabular rows", () => {
    const css = readFileSync(
      resolve(__dirname, "../styles/code-preview.css"),
      "utf8",
    );
    expect(css).toMatch(
      /\.rp-code__scroll\s*\{[^}]*scrollbar-width:\s*thin\s*!important/s,
    );
    expect(css).toMatch(
      /\.rp-code__line\s*\{[^}]*width:\s*max-content/s,
    );
    expect(css).toMatch(
      /\.rp-code__list\s*\{[^}]*width:\s*max-content/s,
    );
  });

  it("renders every line for a short file", () => {
    render(
      <CodePreview code={"const a = 1;\nconst b = 2;\n"} fileName="a.ts" />,
    );
    expect(document.querySelectorAll("[data-line]")).toHaveLength(2);
    expect(document.querySelector(".rp-code")?.getAttribute("data-virtualized")).toBe(
      "0",
    );
  });

  it("marks the active find hit and leaves other hits plain", () => {
    render(
      <CodePreview
        code={"const admin = 1;\nconst admin = 2;\n"}
        fileName="a.ts"
        findQuery="admin"
        findLine={2}
        findOccurrenceOnLine={0}
      />,
    );
    const currentRow = document.querySelector("[data-find-current='1']");
    expect(currentRow?.getAttribute("data-line")).toBe("2");
    expect(
      currentRow?.querySelector("mark[data-find-mark='current']")?.textContent,
    ).toBe("admin");
    expect(document.querySelectorAll("mark.chat-find-mark")).toHaveLength(2);
  });

  it("does not mount every row of a 5000-line file", () => {
    const code = Array.from(
      { length: 5000 },
      (_, i) => `const n${i} = ${i};`,
    ).join("\n");
    render(<CodePreview code={code} fileName="big.ts" />);
    const mounted = document.querySelectorAll("[data-line]").length;
    expect(mounted).toBeGreaterThan(0);
    expect(mounted).toBeLessThan(CODE_PREVIEW_VIRTUALIZE_THRESHOLD);
    expect(document.querySelector(".rp-code")?.getAttribute("data-virtualized")).toBe(
      "1",
    );
  });
});
