/** Read-only knowledge graph. Edges come from page text, never from a second model call. */

import type { WikiGraphSummary } from "@/lib/api/wiki";

export type WikiGraphPage = {
  path: string;
  content: string;
};

export type WikiGraphColor = "warning" | "info" | "accent" | "success" | "danger" | "muted";

export type WikiGraphEdgeDirection = "forward" | "backward" | "mutual";

export type WikiGraphNode = {
  id: string;
  path: string;
  label: string;
  type: string;
  folder: string;
  color: WikiGraphColor;
  linkCount: number;
  outgoing: string[];
  incoming: string[];
  sources: string[];
  excerpt: string;
  searchText: string;
};

export type WikiGraphEdge = {
  source: string;
  target: string;
  weight: number;
  /** Direction relative to `source -> target`. */
  direction: WikiGraphEdgeDirection;
  sharedSources: number;
};

export type WikiGraph = {
  nodes: WikiGraphNode[];
  edges: WikiGraphEdge[];
};

export type WikiGraphSearchMatchField = "label" | "path" | "content";

export type WikiGraphSearchHit = {
  node: WikiGraphNode;
  score: number;
  matchField: WikiGraphSearchMatchField;
};

export type WikiGraphNeighborhood = {
  focus: WikiGraphNode;
  distances: Map<string, number>;
  edgeKeys: Set<string>;
  mutual: WikiGraphNode[];
  outgoing: WikiGraphNode[];
  incoming: WikiGraphNode[];
  secondHop: WikiGraphNode[];
  sharedSourceNodes: Array<{ node: WikiGraphNode; sharedCount: number }>;
};

export type WikiGraphPathStep = {
  from: string;
  to: string;
  /** Direction relative to this step `from -> to`. */
  direction: WikiGraphEdgeDirection;
  weight: number;
  sharedSources: number;
};

export type WikiGraphPath = {
  nodeIds: string[];
  steps: WikiGraphPathStep[];
  totalWeight: number;
};

export type WikiGraphRelationResult = {
  from: WikiGraphNode;
  to: WikiGraphNode;
  sameNode: boolean;
  connected: boolean;
  directEdge: WikiGraphPathStep | null;
  paths: WikiGraphPath[];
  commonNeighbors: WikiGraphNode[];
  sharedSources: string[];
};

const AGGREGATE = new Set(["wiki/index.md", "wiki/overview.md", "wiki/log.md"]);
const TYPE_AFFINITY: Record<string, Record<string, number>> = {
  entity: { concept: 1.2, entity: 0.8, source: 1.0, synthesis: 1.0, query: 0.8 },
  concept: { entity: 1.2, concept: 0.8, source: 1.0, synthesis: 1.2, query: 1.0 },
  source: { entity: 1.0, concept: 1.0, source: 0.5, query: 0.8, synthesis: 1.0 },
  query: { concept: 1.0, entity: 0.8, synthesis: 1.0, source: 0.8, query: 0.5 },
  synthesis: { concept: 1.2, entity: 1.0, source: 1.0, query: 1.0, synthesis: 0.8 },
};

type Draft = {
  id: string;
  path: string;
  label: string;
  type: string;
  folder: string;
  sources: string[];
  links: string[];
  excerpt: string;
  searchText: string;
};

export function wikiGraphEdgeKey(a: string, b: string): string {
  return a < b ? `${a}\0${b}` : `${b}\0${a}`;
}

export function buildWikiGraph(pages: (WikiGraphPage | WikiGraphSummary)[]): WikiGraph {
  const drafts = new Map<string, Draft>();
  for (const page of pages) {
    const path = page.path.trim().replace(/\\/g, "/");
    if (!path.startsWith("wiki/") || !path.endsWith(".md") || AGGREGATE.has(path.toLowerCase())) continue;
    const summary = "title" in page ? page : null;
    const content = "content" in page ? page.content : "";
    const frontmatter = frontmatterBlock(content);
    const type = (summary?.pageType ?? scalar(frontmatter, "type")).toLowerCase();
    if (type === "query") continue;
    const id = path.slice("wiki/".length, -".md".length);
    if (!id || drafts.has(id)) continue;
    const label = summary?.title ?? pageLabel(frontmatter, content, id);
    const folder = id.includes("/") ? id.slice(0, id.indexOf("/")) : "";
    const excerpt = summary?.excerpt ?? extractExcerpt(content);
    const bodyPlain = summary?.excerpt ?? extractPlainSearchText(content);
    drafts.set(id, {
      id,
      path,
      label,
      type: type || "other",
      folder,
      sources: summary?.sources ?? list(frontmatter, "sources"),
      links: summary?.links ?? Array.from(new Set([...wikilinkTargets(content), ...relatedStems(frontmatter)])),
      excerpt,
      searchText: `${label}\n${id}\n${folder}\n${type}\n${bodyPlain}`.toLowerCase(),
    });
  }

  const stems = new Map<string, string[]>();
  const foldedIds = new Map<string, string>();
  for (const id of drafts.keys()) {
    if (!foldedIds.has(id.toLowerCase())) foldedIds.set(id.toLowerCase(), id);
    const stem = id.split("/").pop()?.toLowerCase() ?? "";
    const listForStem = stems.get(stem) ?? [];
    listForStem.push(id);
    stems.set(stem, listForStem);
  }

  const outgoing = new Map<string, Set<string>>();
  const incoming = new Map<string, Set<string>>();
  for (const id of drafts.keys()) {
    outgoing.set(id, new Set());
    incoming.set(id, new Set());
  }
  for (const draft of drafts.values()) {
    for (const raw of draft.links) {
      const target = resolveTarget(raw, drafts, stems, foldedIds);
      if (!target || target === draft.id) continue;
      outgoing.get(draft.id)?.add(target);
      incoming.get(target)?.add(draft.id);
    }
  }

  const seen = new Set<string>();
  const edges: WikiGraphEdge[] = [];
  const adjacency = new Map<string, Set<string>>();
  for (const [id, out] of outgoing) adjacency.set(id, new Set([...out, ...(incoming.get(id) ?? [])]));
  for (const [source, targets] of outgoing) {
    for (const target of targets) {
      const key = wikiGraphEdgeKey(source, target);
      if (seen.has(key)) continue;
      seen.add(key);
      const left = source < target ? source : target;
      const right = source < target ? target : source;
      const leftToRight = outgoing.get(left)?.has(right) ?? false;
      const rightToLeft = outgoing.get(right)?.has(left) ?? false;
      const direction: WikiGraphEdgeDirection =
        leftToRight && rightToLeft ? "mutual" : leftToRight ? "forward" : "backward";
      const leftDraft = drafts.get(left);
      const rightDraft = drafts.get(right);
      const sharedSources =
        leftDraft && rightDraft
          ? rightDraft.sources.filter((item) => leftDraft.sources.includes(item)).length
          : 0;
      edges.push({
        source: left,
        target: right,
        weight: relevance(left, right, drafts, outgoing, incoming, adjacency),
        direction,
        sharedSources,
      });
    }
  }
  edges.sort((a, b) => a.source.localeCompare(b.source) || a.target.localeCompare(b.target));

  const nodes: WikiGraphNode[] = Array.from(drafts.values())
    .map((draft) => {
      const outList = Array.from(outgoing.get(draft.id) ?? []).sort((a, b) => a.localeCompare(b));
      const inList = Array.from(incoming.get(draft.id) ?? []).sort((a, b) => a.localeCompare(b));
      const neighbors = new Set([...outList, ...inList]);
      return {
        id: draft.id,
        path: draft.path,
        label: draft.label,
        type: draft.type,
        folder: draft.folder,
        color: colorFor(draft.folder),
        linkCount: neighbors.size,
        outgoing: outList,
        incoming: inList,
        sources: draft.sources,
        excerpt: draft.excerpt,
        searchText: draft.searchText,
      };
    })
    .sort((a, b) => a.id.localeCompare(b.id));

  return { nodes, edges };
}

export function searchWikiGraph(
  graph: WikiGraph,
  query: string,
  options?: {
    hiddenFolders?: ReadonlySet<string>;
    indexedPaths?: ReadonlySet<string>;
    hideIsolated?: boolean;
    limit?: number;
  },
): WikiGraphSearchHit[] {
  const tokens = query
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean);
  if (tokens.length === 0) return [];
  const hiddenFolders = options?.hiddenFolders;
  const hideIsolated = options?.hideIsolated ?? false;
  const hits: WikiGraphSearchHit[] = [];

  for (const node of graph.nodes) {
    if (hiddenFolders?.has(node.folder)) continue;
    if (hideIsolated && node.linkCount === 0) continue;
    if (!options?.indexedPaths?.has(node.path) && !tokens.every((token) => node.searchText.includes(token))) continue;

    const labelLower = node.label.toLowerCase();
    const idLower = node.id.toLowerCase();
    const joined = tokens.join(" ");
    let score = 0;
    let matchField: WikiGraphSearchMatchField = "content";

    if (labelLower === joined) {
      score += 140;
      matchField = "label";
    } else if (labelLower.startsWith(joined)) {
      score += 95;
      matchField = "label";
    } else if (tokens.every((token) => labelLower.includes(token))) {
      score += 60;
      matchField = "label";
    } else if (tokens.some((token) => labelLower.includes(token))) {
      score += 36;
      matchField = "label";
    } else if (tokens.every((token) => idLower.includes(token))) {
      score += 32;
      matchField = "path";
    } else if (tokens.some((token) => idLower.includes(token))) {
      score += 20;
      matchField = "path";
    } else {
      score += 12;
      matchField = "content";
    }

    score += Math.min(node.linkCount, 24) * 0.4;
    hits.push({ node, score, matchField });
  }

  hits.sort(
    (a, b) =>
      b.score - a.score ||
      b.node.linkCount - a.node.linkCount ||
      a.node.label.localeCompare(b.node.label),
  );
  if (options?.limit && options.limit > 0) {
    return hits.slice(0, options.limit);
  }
  return hits;
}

export function collectNeighborhood(
  graph: WikiGraph,
  focusId: string,
  maxHops: 1 | 2 = 1,
): WikiGraphNeighborhood | null {
  const nodeMap = new Map(graph.nodes.map((node) => [node.id, node]));
  const focus = nodeMap.get(focusId);
  if (!focus) return null;

  const adjacency = buildAdjacency(graph);
  const distances = new Map<string, number>([[focusId, 0]]);
  const queue: string[] = [focusId];

  for (let i = 0; i < queue.length; i++) {
    const current = queue[i];
    const dist = distances.get(current) ?? 0;
    if (dist >= maxHops) continue;
    for (const neighbor of adjacency.get(current) ?? []) {
      if (distances.has(neighbor)) continue;
      distances.set(neighbor, dist + 1);
      queue.push(neighbor);
    }
  }

  const edgeKeys = new Set<string>();
  for (const edge of graph.edges) {
    const dSource = distances.get(edge.source);
    const dTarget = distances.get(edge.target);
    if (dSource === undefined || dTarget === undefined) continue;
    if (maxHops === 1) {
      if (dSource === 0 || dTarget === 0) edgeKeys.add(wikiGraphEdgeKey(edge.source, edge.target));
    } else if (dSource + dTarget <= 3) {
      edgeKeys.add(wikiGraphEdgeKey(edge.source, edge.target));
    }
  }

  const outSet = new Set(focus.outgoing);
  const inSet = new Set(focus.incoming);
  const mutualIds: string[] = [];
  const onlyOutIds: string[] = [];
  const onlyInIds: string[] = [];

  for (const id of outSet) {
    if (inSet.has(id)) mutualIds.push(id);
    else onlyOutIds.push(id);
  }
  for (const id of inSet) {
    if (!outSet.has(id)) onlyInIds.push(id);
  }

  const byImportance = (a: WikiGraphNode, b: WikiGraphNode) =>
    b.linkCount - a.linkCount || a.label.localeCompare(b.label);
  const resolveList = (ids: string[]) =>
    ids
      .map((id) => nodeMap.get(id))
      .filter((node): node is WikiGraphNode => Boolean(node))
      .sort(byImportance);

  const secondHop: WikiGraphNode[] = [];
  for (const [id, dist] of distances) {
    if (dist === 2) {
      const node = nodeMap.get(id);
      if (node) secondHop.push(node);
    }
  }
  secondHop.sort(byImportance);

  const directNeighbors = new Set([...outSet, ...inSet, focusId]);
  const sharedSourceNodes: Array<{ node: WikiGraphNode; sharedCount: number }> = [];
  if (focus.sources.length > 0) {
    const focusSources = new Set(focus.sources);
    for (const candidate of graph.nodes) {
      if (directNeighbors.has(candidate.id) || candidate.sources.length === 0) continue;
      let sharedCount = 0;
      for (const src of candidate.sources) {
        if (focusSources.has(src)) sharedCount += 1;
      }
      if (sharedCount > 0) {
        sharedSourceNodes.push({ node: candidate, sharedCount });
      }
    }
    sharedSourceNodes.sort(
      (a, b) =>
        b.sharedCount - a.sharedCount ||
        b.node.linkCount - a.node.linkCount ||
        a.node.label.localeCompare(b.node.label),
    );
  }

  return {
    focus,
    distances,
    edgeKeys,
    mutual: resolveList(mutualIds),
    outgoing: resolveList(onlyOutIds),
    incoming: resolveList(onlyInIds),
    secondHop,
    sharedSourceNodes: sharedSourceNodes.slice(0, 8),
  };
}

export function findWikiGraphRelations(
  graph: WikiGraph,
  fromId: string,
  toId: string,
  options?: { maxPaths?: number; maxDepth?: number },
): WikiGraphRelationResult | null {
  const nodeMap = new Map(graph.nodes.map((node) => [node.id, node]));
  const from = nodeMap.get(fromId);
  const to = nodeMap.get(toId);
  if (!from || !to) return null;

  const sharedSources = from.sources.filter((src) => to.sources.includes(src));

  if (fromId === toId) {
    return {
      from,
      to,
      sameNode: true,
      connected: true,
      directEdge: null,
      paths: [{ nodeIds: [fromId], steps: [], totalWeight: 0 }],
      commonNeighbors: [],
      sharedSources,
    };
  }

  const adjacency = buildAdjacency(graph);
  const edgeLookup = new Map<string, WikiGraphEdge>();
  for (const edge of graph.edges) {
    edgeLookup.set(wikiGraphEdgeKey(edge.source, edge.target), edge);
  }

  const makeStep = (a: string, b: string): WikiGraphPathStep | null => {
    const edge = edgeLookup.get(wikiGraphEdgeKey(a, b));
    if (!edge) return null;
    let direction: WikiGraphEdgeDirection = edge.direction;
    if (edge.direction !== "mutual") {
      // edge.direction is relative to edge.source -> edge.target
      const sameOrder = edge.source === a && edge.target === b;
      if (!sameOrder) {
        direction = edge.direction === "forward" ? "backward" : "forward";
      }
    }
    return {
      from: a,
      to: b,
      direction,
      weight: edge.weight,
      sharedSources: edge.sharedSources,
    };
  };

  const directEdge = makeStep(fromId, toId);

  const fromNeighbors = adjacency.get(fromId) ?? new Set<string>();
  const toNeighbors = adjacency.get(toId) ?? new Set<string>();
  const commonNeighbors: WikiGraphNode[] = [];
  for (const id of fromNeighbors) {
    if (id === toId || !toNeighbors.has(id)) continue;
    const node = nodeMap.get(id);
    if (node) commonNeighbors.push(node);
  }
  commonNeighbors.sort((a, b) => b.linkCount - a.linkCount || a.label.localeCompare(b.label));

  // First find shortest distance via BFS so we can bound multi-path search cleanly.
  const distFromStart = new Map<string, number>([[fromId, 0]]);
  const bfsQueue: string[] = [fromId];
  const previous = new Map<string, string>();
  let shortestDist: number | null = null;
  const maxDepth = options?.maxDepth ?? 6;

  for (let i = 0; i < bfsQueue.length; i++) {
    const current = bfsQueue[i];
    const dist = distFromStart.get(current) ?? 0;
    if (shortestDist !== null && dist >= shortestDist) continue;
    if (dist >= maxDepth) continue;
    for (const next of adjacency.get(current) ?? []) {
      if (distFromStart.has(next)) continue;
      const nextDist = dist + 1;
      distFromStart.set(next, nextDist);
      previous.set(next, current);
      if (next === toId) {
        shortestDist = nextDist;
        break;
      }
      bfsQueue.push(next);
    }
  }

  if (shortestDist === null) {
    return {
      from,
      to,
      sameNode: false,
      connected: false,
      directEdge,
      paths: [],
      commonNeighbors,
      sharedSources,
    };
  }

  // Enumerate simple paths up to min(maxDepth, shortestDist + 1), capped for responsiveness.
  const maxPaths = options?.maxPaths ?? 3;
  const searchDepth = Math.min(maxDepth, shortestDist + 1);
  const rawPaths: string[][] = [];
  const visited = new Set<string>([fromId]);
  const stack: string[] = [fromId];
  let explorations = 0;
  const MAX_EXPLORATIONS = 2000;

  const dfs = (current: string, depth: number) => {
    if (rawPaths.length >= 24 || explorations >= MAX_EXPLORATIONS) return;
    explorations += 1;
    if (current === toId) {
      rawPaths.push([...stack]);
      return;
    }
    if (depth >= searchDepth) return;
    const neighbors = Array.from(adjacency.get(current) ?? []).sort((a, b) => {
      if (a === toId) return -1;
      if (b === toId) return 1;
      const wa = edgeLookup.get(wikiGraphEdgeKey(current, a))?.weight ?? 0;
      const wb = edgeLookup.get(wikiGraphEdgeKey(current, b))?.weight ?? 0;
      return wb - wa || a.localeCompare(b);
    });
    for (const next of neighbors) {
      if (visited.has(next)) continue;
      visited.add(next);
      stack.push(next);
      dfs(next, depth + 1);
      stack.pop();
      visited.delete(next);
    }
  };

  dfs(fromId, 0);
  // Dense graphs can exhaust the alternative-path budget before DFS reaches
  // the target. Keep the shortest path already established by BFS.
  if (!rawPaths.some(path => path.length === shortestDist + 1)) {
    const shortest = [toId];
    while (shortest[0] !== fromId) shortest.unshift(previous.get(shortest[0])!);
    rawPaths.push(shortest);
  }

  const builtPaths: WikiGraphPath[] = rawPaths
    .map((nodeIds) => {
      const steps: WikiGraphPathStep[] = [];
      let totalWeight = 0;
      for (let i = 0; i < nodeIds.length - 1; i += 1) {
        const step = makeStep(nodeIds[i], nodeIds[i + 1]);
        if (step) {
          steps.push(step);
          totalWeight += step.weight;
        }
      }
      return { nodeIds, steps, totalWeight };
    })
    .sort(
      (a, b) =>
        a.steps.length - b.steps.length ||
        b.totalWeight - a.totalWeight ||
        a.nodeIds.join("\0").localeCompare(b.nodeIds.join("\0")),
    )
    .slice(0, maxPaths);

  return {
    from,
    to,
    sameNode: false,
    connected: builtPaths.length > 0,
    directEdge,
    paths: builtPaths,
    commonNeighbors,
    sharedSources,
  };
}

function buildAdjacency(graph: WikiGraph): Map<string, Set<string>> {
  const adjacency = new Map<string, Set<string>>();
  for (const node of graph.nodes) adjacency.set(node.id, new Set());
  for (const edge of graph.edges) {
    adjacency.get(edge.source)?.add(edge.target);
    adjacency.get(edge.target)?.add(edge.source);
  }
  return adjacency;
}

function relevance(
  source: string,
  target: string,
  drafts: Map<string, Draft>,
  outgoing: Map<string, Set<string>>,
  incoming: Map<string, Set<string>>,
  adjacency: Map<string, Set<string>>,
): number {
  const left = drafts.get(source);
  const right = drafts.get(target);
  if (!left || !right) return 1;
  const forward = outgoing.get(source)?.has(target) ? 1 : 0;
  const backward = outgoing.get(target)?.has(source) ? 1 : 0;
  const shared = right.sources.filter((item) => left.sources.includes(item)).length;
  const degreeOf = (id: string) => (outgoing.get(id)?.size ?? 0) + (incoming.get(id)?.size ?? 0);
  let adamic = 0;
  let leftNeighbors = adjacency.get(source)!;
  let rightNeighbors = adjacency.get(target)!;
  if (rightNeighbors.size > leftNeighbors.size) [leftNeighbors, rightNeighbors] = [rightNeighbors, leftNeighbors];
  for (const neighbor of rightNeighbors) {
    if (!leftNeighbors.has(neighbor)) continue;
    adamic += 1 / Math.log(Math.max(degreeOf(neighbor), 2));
  }
  const affinity = TYPE_AFFINITY[left.type]?.[right.type] ?? 0.5;
  return forward * 3 + backward * 3 + shared * 4 + adamic * 1.5 + affinity;
}

function resolveTarget(raw: string, drafts: Map<string, Draft>, stems: Map<string, string[]>, foldedIds: Map<string, string>): string | null {
  const target = raw.trim().replace(/\\/g, "/").replace(/\.md$/i, "").replace(/^wiki\//i, "");
  if (!target) return null;
  if (drafts.has(target)) return target;
  const folded = target.toLowerCase();
  const exact = foldedIds.get(folded);
  if (exact) return exact;
  if (target.includes("/")) return null;
  const matches = stems.get(folded) ?? [];
  return matches.length === 1 ? matches[0] : null;
}

const FOLDER_COLOR: Record<string, WikiGraphColor> = {
  concepts: "accent",
  themes: "accent",
  thesis: "accent",
  entities: "success",
  characters: "success",
  stakeholders: "success",
  decisions: "warning",
  meetings: "warning",
  plot: "warning",
  projects: "danger",
  comparisons: "danger",
  habits: "danger",
  sources: "info",
  overview: "info",
  queries: "info",
  goals: "info",
  synthesis: "info",
  reflections: "info",
};

function colorFor(folder: string): WikiGraphColor {
  if (!folder) return "muted";
  const known = FOLDER_COLOR[folder];
  if (known) return known;
  const palette: WikiGraphColor[] = ["accent", "success", "warning", "danger", "info"];
  let hash = 0;
  for (const char of folder) hash = (hash * 33 + char.charCodeAt(0)) >>> 0;
  return palette[hash % palette.length];
}

function pageLabel(frontmatter: string, content: string, id: string): string {
  const title = scalar(frontmatter, "title");
  if (title) return title;
  const heading = content.match(/^#\s+(.+)$/m)?.[1]?.trim();
  if (heading) return heading;
  return id.split("/").pop() || id;
}

function stripFrontmatter(content: string): string {
  return content.replace(/^---\r?\n[\s\S]*?\r?\n---\r?\n?/, "");
}

function cleanMarkdownInline(text: string): string {
  return text
    .replace(/\[\[([^\]|#]+)(?:#[^\]|]+)?\|([^\]]+)\]\]/g, "$2")
    .replace(/\[\[([^\]|#]+)(?:#[^\]|]+)?\]\]/g, "$1")
    .replace(/!\[[^\]]*\]\([^)]*\)/g, "")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/[`*_~>#]/g, "")
    .replace(/\s+/g, " ")
    .trim();
}

function extractExcerpt(content: string): string {
  const body = stripFrontmatter(content).replace(/```[\s\S]*?```/g, "");
  const lines = body.split(/\r?\n/);
  const paragraph: string[] = [];
  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (!line) {
      if (paragraph.length > 0) break;
      continue;
    }
    if (/^#{1,6}\s/.test(line) || /^[-*_]{3,}$/.test(line)) {
      if (paragraph.length > 0) break;
      continue;
    }
    paragraph.push(line.replace(/^[-*+]\s+/, ""));
  }
  const cleaned = cleanMarkdownInline(paragraph.join(" "));
  if (cleaned.length <= 140) return cleaned;
  return `${cleaned.slice(0, 139).trimEnd()}…`;
}

function extractPlainSearchText(content: string): string {
  const body = stripFrontmatter(content).replace(/```[\s\S]*?```/g, " ");
  return cleanMarkdownInline(body);
}

function wikilinkTargets(content: string): string[] {
  const links: string[] = [];
  for (const match of content.matchAll(/\[\[([^\]|#]+)(?:#[^\]|]+)?(?:\|[^\]]+)?\]\]/g)) {
    const target = match[1]?.trim().replace(/\\/g, "/").replace(/\.md$/i, "").replace(/^wiki\//i, "");
    if (target) links.push(target);
  }
  return links;
}

function relatedStems(frontmatter: string): string[] {
  return list(frontmatter, "related")
    .map((value) =>
      value
        .trim()
        .replace(/^\[\[|\]\]$/g, "")
        .split("|")[0]
        .split("#")[0]
        .replace(/\\/g, "/")
        .replace(/\.md$/i, "")
        .split("/")
        .pop()
        ?.trim() ?? "",
    )
    .filter(Boolean);
}

function frontmatterBlock(content: string): string {
  return content.match(/^---\r?\n([\s\S]*?)\r?\n---/)?.[1] ?? "";
}

function scalar(block: string, key: string): string {
  const match = block.match(new RegExp(`^${key}:\\s*(.+)$`, "im"));
  if (!match) return "";
  let value = match[1].trim();
  if (value.startsWith("[") || value.startsWith("|") || value.startsWith(">")) return "";
  if (
    (value.startsWith('"') && value.endsWith('"')) ||
    (value.startsWith("'") && value.endsWith("'"))
  ) {
    value = value.slice(1, -1).trim();
  }
  return value;
}

function list(block: string, key: string): string[] {
  const inline = block.match(new RegExp(`^${key}:\\s*\\[([^\\]]*)\\]`, "im"));
  if (inline) {
    return inline[1]
      .split(",")
      .map((item) => item.trim().replace(/^["']|["']$/g, ""))
      .filter(Boolean);
  }
  const lines = block.split(/\r?\n/);
  const start = lines.findIndex((line) => new RegExp(`^${key}:\\s*$`, "i").test(line));
  if (start < 0) return [];
  const items: string[] = [];
  for (const line of lines.slice(start + 1)) {
    const item = line.match(/^\s+-\s+(.*)$/);
    if (!item) break;
    const value = item[1].trim().replace(/^["']|["']$/g, "");
    if (value) items.push(value);
  }
  return items;
}
