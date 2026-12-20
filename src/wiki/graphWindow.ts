import type { WikiGraph, WikiGraphNode } from "./graph";

export const PAGE_SIZE = 600;

// Keep the full model for navigation. Only the current slice and its focus
// context are sent to Sigma. Order the overview round-robin across folders.
export function overview(nodes: WikiGraphNode[]) {
  const groups = new Map<string, WikiGraphNode[]>();
  for (const node of nodes) {
    const group = groups.get(node.folder) ?? [];
    group.push(node);
    groups.set(node.folder, group);
  }
  const buckets: WikiGraphNode[][] = [];
  for (const group of groups.values()) {
    group.sort((a, b) => b.linkCount - a.linkCount);
    group.forEach((node, i) => {
      if (!buckets[i]) buckets[i] = [];
      buckets[i].push(node);
    });
  }
  return buckets.flat();
}

export function graphWindow(
  graph: WikiGraph,
  ordered: WikiGraphNode[],
  page: number,
  pinned: Set<string>,
  neighbors?: Iterable<string>,
): WikiGraph {
  if (graph.nodes.length <= PAGE_SIZE) return graph;
  const ids = new Set(pinned);
  for (const node of ordered.slice(page * PAGE_SIZE, (page + 1) * PAGE_SIZE)) ids.add(node.id);
  if (neighbors) {
    for (const id of neighbors) {
      if (ids.size >= PAGE_SIZE + 200) break;
      ids.add(id);
    }
  }
  return {
    nodes: graph.nodes.filter((n) => ids.has(n.id)),
    edges: graph.edges.filter((e) => ids.has(e.source) && ids.has(e.target)),
  };
}
