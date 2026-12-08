/**
 * In-file find for the resource preview (current tab text only).
 * Case-insensitive, non-overlapping — same scan as chat find, without messages.
 */

export type PreviewFindMatch = {
  /** 0-based index among all matches. */
  index: number;
  start: number;
  end: number;
  /** 1-based line number in `text`. */
  line: number;
  /** 0-based occurrence of the query on that line. */
  occurrenceOnLine: number;
};

/** Active hit to scroll and mark in the current file preview. */
export type PreviewFindHighlight = {
  query: string;
  /** 1-based line of the active match. */
  revealLine: number | null;
  /** 0-based occurrence of the query on that line. */
  occurrenceOnLine: number | null;
};

export type PreviewFindKeyTarget = {
  inFilesWorkspace: boolean;
  inCodeEditor: boolean;
  searchable: boolean;
};

/** Where Ctrl/Cmd+F should go. `code-editor` means do not intercept. */
export type PreviewFindKeyRoute = "chat" | "code-editor" | "preview";

const NON_TEXT_PREVIEW_KINDS = new Set([
  "html",
  "image",
  "audio",
  "video",
  "binary",
  "pdf",
  "docx",
  "xlsx",
  "pptx",
  "odf",
  "office",
]);

/** Text previews that render source or markdown. HTML / media / office do not. */
export function isPreviewTextSearchable(kind: string | null | undefined): boolean {
  const k = (kind || "text").toLowerCase();
  if (NON_TEXT_PREVIEW_KINDS.has(k)) return false;
  if (k.startsWith("doc")) return false;
  return true;
}

/**
 * String the preview actually shows. JSON is pretty-printed the same way as
 * CodePreview, so match lines line up with the gutter.
 */
export function previewSearchText(
  kind: string | null | undefined,
  text: string,
): string {
  if ((kind || "").toLowerCase() !== "json") return text;
  try {
    return JSON.stringify(JSON.parse(text || "{}"), null, 2);
  } catch {
    return text;
  }
}

export function findPreviewMatches(
  text: string,
  query: string,
): PreviewFindMatch[] {
  const q = query.trim();
  if (!q || !text) return [];
  const qLower = q.toLowerCase();
  const lower = text.toLowerCase();
  const out: PreviewFindMatch[] = [];
  let from = 0;
  let line = 1;
  let lineStart = 0;
  let occurrenceOnLine = 0;

  while (from < lower.length) {
    const at = lower.indexOf(qLower, from);
    if (at < 0) break;
    while (true) {
      const nl = text.indexOf("\n", lineStart);
      if (nl < 0 || nl >= at) break;
      line += 1;
      lineStart = nl + 1;
      occurrenceOnLine = 0;
    }
    out.push({
      index: out.length,
      start: at,
      end: at + q.length,
      line,
      occurrenceOnLine,
    });
    occurrenceOnLine += 1;
    from = at + q.length;
    const matched = text.slice(at, at + q.length);
    const extraLines = matched.split("\n").length - 1;
    if (extraLines > 0) {
      line += extraLines;
      const lastNl = matched.lastIndexOf("\n");
      lineStart = at + lastNl + 1;
      occurrenceOnLine = 0;
    }
  }
  return out;
}

/** Next / previous match index with wrap-around. */
export function stepPreviewFindIndex(
  current: number,
  total: number,
  direction: 1 | -1,
): number {
  if (total <= 0) return 0;
  if (current < 0 || current >= total) {
    return direction === 1 ? 0 : total - 1;
  }
  return (current + direction + total) % total;
}

export function sectionIndexForLine(
  sections: readonly { startLine: number; lineCount: number }[],
  line: number,
): number {
  if (sections.length === 0) return 0;
  for (let i = 0; i < sections.length; i++) {
    const section = sections[i]!;
    const end = section.startLine + section.lineCount;
    if (line >= section.startLine && line < end) return i;
  }
  if (line < sections[0]!.startLine) return 0;
  return sections.length - 1;
}

/**
 * Index of the match at `line` / `occurrenceOnLine` inside `text`
 * (a whole file, or one markdown section whose lines are renumbered from 1).
 * -1 when that hit is not in the text.
 */
export function ordinalInText(
  text: string,
  query: string,
  line: number,
  occurrenceOnLine: number,
): number {
  const hits = findPreviewMatches(text, query);
  return hits.findIndex(
    (hit) => hit.line === line && hit.occurrenceOnLine === occurrenceOnLine,
  );
}

export function routePreviewFindKey(
  input: PreviewFindKeyTarget,
): PreviewFindKeyRoute {
  if (!input.inFilesWorkspace) return "chat";
  if (input.inCodeEditor) return "code-editor";
  if (!input.searchable) return "chat";
  return "preview";
}

const FILES_WORKSPACE_SELECTOR = "[data-files-workspace]";
const CODE_EDITOR_SELECTOR = ".cm-editor";

/** Read the Ctrl/Cmd+F route off the focused node. Safe when `target` is a text node. */
export function previewFindKeyTargetFromNode(
  target: EventTarget | null,
): PreviewFindKeyTarget {
  const el =
    target instanceof Element
      ? target
      : target instanceof Node
        ? target.parentElement
        : null;
  if (!el || typeof el.closest !== "function") {
    return { inFilesWorkspace: false, inCodeEditor: false, searchable: false };
  }
  const workspace = el.closest(FILES_WORKSPACE_SELECTOR);
  return {
    inFilesWorkspace: !!workspace,
    inCodeEditor: !!el.closest(CODE_EDITOR_SELECTOR),
    searchable: workspace?.getAttribute("data-preview-findable") === "1",
  };
}
