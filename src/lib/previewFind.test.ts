import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import {
  findPreviewMatches,
  isPreviewTextSearchable,
  ordinalInText,
  previewSearchText,
  routePreviewFindKey,
  sectionIndexForLine,
  stepPreviewFindIndex,
} from "./previewFind";

describe("findPreviewMatches", () => {
  it("returns nothing for a blank query", () => {
    expect(findPreviewMatches("admin", "  ")).toEqual([]);
    expect(findPreviewMatches("admin", "")).toEqual([]);
    expect(findPreviewMatches("", "admin")).toEqual([]);
  });

  it("matches case-insensitively and keeps source casing in the span", () => {
    const hits = findPreviewMatches("Admin and admin", "aDmIn");
    expect(hits).toHaveLength(2);
    expect(hits[0]).toMatchObject({ index: 0, start: 0, end: 5, line: 1, occurrenceOnLine: 0 });
    expect(hits[1]).toMatchObject({ index: 1, start: 10, end: 15, line: 1, occurrenceOnLine: 1 });
  });

  it("advances by the query length so overlapping runs do not double-count", () => {
    const hits = findPreviewMatches("aaa", "aa");
    expect(hits).toHaveLength(1);
    expect(hits[0]).toMatchObject({ start: 0, end: 2 });
  });

  it("counts lines and per-line occurrences", () => {
    const hits = findPreviewMatches("foo foo\nfoo", "foo");
    expect(hits.map((hit) => [hit.line, hit.occurrenceOnLine])).toEqual([
      [1, 0],
      [1, 1],
      [2, 0],
    ]);
  });
});

describe("stepPreviewFindIndex", () => {
  it("wraps forward and backward", () => {
    expect(stepPreviewFindIndex(2, 3, 1)).toBe(0);
    expect(stepPreviewFindIndex(0, 3, -1)).toBe(2);
  });

  it("stays at 0 when there are no matches", () => {
    expect(stepPreviewFindIndex(4, 0, 1)).toBe(0);
  });
});

describe("sectionIndexForLine", () => {
  const sections = [
    { startLine: 1, lineCount: 4 },
    { startLine: 5, lineCount: 10 },
    { startLine: 15, lineCount: 2 },
  ];

  it("maps a line onto the section that contains it", () => {
    expect(sectionIndexForLine(sections, 1)).toBe(0);
    expect(sectionIndexForLine(sections, 5)).toBe(1);
    expect(sectionIndexForLine(sections, 14)).toBe(1);
    expect(sectionIndexForLine(sections, 16)).toBe(2);
  });

  it("clamps lines outside the file", () => {
    expect(sectionIndexForLine(sections, 0)).toBe(0);
    expect(sectionIndexForLine(sections, 99)).toBe(2);
    expect(sectionIndexForLine([], 3)).toBe(0);
  });
});

describe("ordinalInText", () => {
  it("finds the hit inside a section whose lines start at 1", () => {
    const section = "alpha\nbeta beta";
    expect(ordinalInText(section, "beta", 2, 1)).toBe(1);
    expect(ordinalInText(section, "beta", 2, 0)).toBe(0);
    expect(ordinalInText(section, "nope", 1, 0)).toBe(-1);
  });
});

describe("previewSearchText", () => {
  it("pretty-prints JSON and leaves other kinds alone", () => {
    expect(previewSearchText("json", '{"a":1}')).toBe('{\n  "a": 1\n}');
    expect(previewSearchText("code", '{"a":1}')).toBe('{"a":1}');
    expect(previewSearchText("json", "not json")).toBe("not json");
  });
});

describe("isPreviewTextSearchable", () => {
  it("allows source and markdown and rejects media, office, and html", () => {
    expect(isPreviewTextSearchable("markdown")).toBe(true);
    expect(isPreviewTextSearchable("code")).toBe(true);
    expect(isPreviewTextSearchable("json")).toBe(true);
    expect(isPreviewTextSearchable("css")).toBe(true);
    expect(isPreviewTextSearchable(null)).toBe(true);
    expect(isPreviewTextSearchable("html")).toBe(false);
    expect(isPreviewTextSearchable("image")).toBe(false);
    expect(isPreviewTextSearchable("pdf")).toBe(false);
    expect(isPreviewTextSearchable("docx")).toBe(false);
  });
});

describe("routePreviewFindKey", () => {
  it("keeps chat find when focus is outside the files workspace", () => {
    expect(
      routePreviewFindKey({
        inFilesWorkspace: false,
        inCodeEditor: false,
        searchable: true,
      }),
    ).toBe("chat");
  });

  it("does not intercept when focus is in the code editor", () => {
    expect(
      routePreviewFindKey({
        inFilesWorkspace: true,
        inCodeEditor: true,
        searchable: true,
      }),
    ).toBe("code-editor");
  });

  it("opens preview find for a searchable file", () => {
    expect(
      routePreviewFindKey({
        inFilesWorkspace: true,
        inCodeEditor: false,
        searchable: true,
      }),
    ).toBe("preview");
  });

  it("leaves non-text previews on chat find", () => {
    expect(
      routePreviewFindKey({
        inFilesWorkspace: true,
        inCodeEditor: false,
        searchable: false,
      }),
    ).toBe("chat");
  });
});

describe("preview find scroll wiring", () => {
  it("code preview pins active hits to the top of the viewport", () => {
    const src = readFileSync(
      resolve(__dirname, "../components/CodePreview.tsx"),
      "utf8",
    );
    expect(src).toContain(
      'finding && findScrollLine != null ? "start" : "nearest"',
    );
    expect(src).toContain("scrollHitIntoNestedScroller");
    expect(src).toContain('[data-find-mark="current"]');
  });

  it("markdown preview scrolls the nested pane, not scrollIntoView", () => {
    const src = readFileSync(
      resolve(__dirname, "../components/MarkdownPreview.tsx"),
      "utf8",
    );
    expect(src).not.toMatch(/scrollIntoView\s*\(/);
    expect(src).toContain("scrollHitIntoNestedScroller");
    expect(src).toContain('inline: "nearest"');
  });
});
