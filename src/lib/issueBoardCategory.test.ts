import { describe, expect, it } from "vitest";
import {
  categoryKind,
  categoryLabel,
  categorySwatch,
  filterIssuesByCategory,
  isBuiltinCategory,
} from "./issueBoardCategory";

const tr = (key: string) => key;

describe("issue categories", () => {
  it("uses a stored name after a rename", () => {
    expect(categoryLabel(tr, { id: "requirement", name: "需求稿" })).toBe("需求稿");
  });

  it("uses the catalog key while a preset name is empty", () => {
    expect(categoryLabel(tr, { id: "bugfix", name: "  " })).toBe("issueBoard.category.bugfix");
    expect(isBuiltinCategory("other")).toBe(true);
    expect(isBuiltinCategory("custom")).toBe(false);
  });

  it("gives each preset its own card kind and treats the rest as custom", () => {
    expect(categoryKind("requirement")).toBe("requirement");
    expect(categoryKind("design")).toBe("design");
    expect(categoryKind("development")).toBe("development");
    expect(categoryKind("bugfix")).toBe("bugfix");
    expect(categoryKind("other")).toBe("other");
    expect(categoryKind("made-up")).toBe("custom");
    expect(categoryKind(null)).toBe("custom");
  });

  it("keeps a known swatch and falls back when the color is missing", () => {
    const categories = [
      { id: "bugfix", swatch: "rose" },
      { id: "custom", swatch: "nope" },
    ];
    expect(categorySwatch(categories, "bugfix")).toBe("rose");
    expect(categorySwatch(categories, "custom")).toBe("gray");
    expect(categorySwatch(categories, "missing")).toBe("gray");
  });

  it("filters cards and keeps every card when the filter is all", () => {
    const issues = [{ categoryId: "bugfix" }, { categoryId: "other" }];
    expect(filterIssuesByCategory(issues, "all")).toHaveLength(2);
    expect(filterIssuesByCategory(issues, "")).toHaveLength(2);
    expect(filterIssuesByCategory(issues, "bugfix")).toEqual([{ categoryId: "bugfix" }]);
  });
});
