import Graph from "graphology";
import forceAtlas2 from "graphology-layout-forceatlas2";
import type { WikiGraph, WikiGraphNode } from "./graph";

export type WikiGraphLayoutMode = "force" | "radial" | "cluster" | "hierarchy" | "circle";

export const WIKI_GRAPH_LAYOUT_MODES: readonly WikiGraphLayoutMode[] = [
  "force",
  "radial",
  "cluster",
  "hierarchy",
  "circle",
] as const;

export type Point2D = { x: number; y: number };

const GOLDEN_ANGLE = Math.PI * (3 - Math.sqrt(5));

export function isWikiGraphLayoutMode(value: string): value is WikiGraphLayoutMode {
  return (WIKI_GRAPH_LAYOUT_MODES as readonly string[]).includes(value);
}

/**
 * Compute deterministic 2D node coordinates for the requested graph layout.
 * All layouts normalize their final positions into a balanced scale so Sigma's
 * camera framing stays consistent when switching modes.
 */
export function computeWikiGraphLayout(
  model: WikiGraph,
  mode: WikiGraphLayoutMode,
  options?: { layoutCap?: number },
): Map<string, Point2D> {
  const nodes = model.nodes;
  const positions = new Map<string, Point2D>();
  if (nodes.length === 0) return positions;
  if (nodes.length === 1) {
    positions.set(nodes[0].id, { x: 0, y: 0 });
    return positions;
  }

  switch (mode) {
    case "force":
      return computeForceLayout(model, options?.layoutCap ?? Infinity);
    case "radial":
      return computeRadialLayout(model);
    case "cluster":
      return computeClusterLayout(model);
    case "hierarchy":
      return computeHierarchyLayout(model);
    case "circle":
      return computeCircleLayout(model);
  }
}

function computeForceLayout(model: WikiGraph, layoutCap: number): Map<string, Point2D> {
  const linkedNodes = model.nodes.filter((node) => node.linkCount > 0);
  const isolatedNodes = model.nodes.filter((node) => node.linkCount === 0);

  if (linkedNodes.length <= 1) {
    return computeClusterLayout(model);
  }

  const graph = new Graph();
  const folderOrder = uniqueFolders(linkedNodes);
  const folderAngle = new Map(
    folderOrder.map((folder, index) => [
      folder,
      (Math.PI * 2 * index) / Math.max(folderOrder.length, 1),
    ]),
  );

  // Seed linked nodes in a compact phyllotaxis spiral biased by folder sector
  // so ForceAtlas2 converges into tight, legible communities rather than an outer ring.
  const sortedLinked = [...linkedNodes].sort(
    (a, b) =>
      a.folder.localeCompare(b.folder) ||
      b.linkCount - a.linkCount ||
      a.id.localeCompare(b.id),
  );
  sortedLinked.forEach((node, index) => {
    const baseAngle = (folderAngle.get(node.folder) ?? 0) + index * GOLDEN_ANGLE * 0.35;
    const radius = 14 * Math.sqrt(index + 1);
    graph.addNode(node.id, {
      x: Math.cos(baseAngle) * radius,
      y: Math.sin(baseAngle) * radius,
      size: 3.5 + Math.min(6, Math.sqrt(node.linkCount) * 1.1),
    });
  });

  for (const edge of model.edges) {
    if (!graph.hasNode(edge.source) || !graph.hasNode(edge.target)) continue;
    graph.addEdge(edge.source, edge.target, {
      weight: Math.max(1, edge.weight),
    });
  }

  if (sortedLinked.length <= layoutCap) {
    try {
      forceAtlas2.assign(graph, {
        iterations: sortedLinked.length > 500 ? 80 : sortedLinked.length > 180 ? 180 : 260,
        settings: {
          linLogMode: true,
          gravity: 0.9,
          scalingRatio: 12,
          slowDown: 1.5,
          adjustSizes: true,
          outboundAttractionDistribution: true,
          edgeWeightInfluence: 1,
          barnesHutOptimize: sortedLinked.length > 90,
        },
      });
    } catch {
      // Keep spiral positions if ForceAtlas2 throws.
    }
  }

  const positions = new Map<string, Point2D>();
  graph.forEachNode((id, attrs) => {
    const x = typeof attrs.x === "number" && Number.isFinite(attrs.x) ? attrs.x : 0;
    const y = typeof attrs.y === "number" && Number.isFinite(attrs.y) ? attrs.y : 0;
    positions.set(id, { x, y });
  });

  normalizePoints(positions, 100);

  // Place isolated nodes neatly on an outer halo so they never blow up the force scale.
  if (isolatedNodes.length > 0) {
    const sortedIso = [...isolatedNodes].sort(
      (a, b) => a.folder.localeCompare(b.folder) || a.label.localeCompare(b.label),
    );
    const haloRadius = 124;
    sortedIso.forEach((node, index) => {
      const angle = (Math.PI * 2 * index) / sortedIso.length - Math.PI / 2;
      positions.set(node.id, {
        x: Math.cos(angle) * haloRadius,
        y: Math.sin(angle) * haloRadius,
      });
    });
  }

  return positions;
}

function computeRadialLayout(model: WikiGraph): Map<string, Point2D> {
  const positions = new Map<string, Point2D>();
  const sorted = [...model.nodes].sort(
    (a, b) =>
      b.linkCount - a.linkCount ||
      a.folder.localeCompare(b.folder) ||
      a.label.localeCompare(b.label),
  );

  // Partition nodes into concentric shells with growing capacities.
  const rings: WikiGraphNode[][] = [];
  let cursor = 0;
  let ringIndex = 0;
  while (cursor < sorted.length) {
    const capacity = ringIndex === 0 ? (sorted.length > 10 ? 1 : 3) : Math.round(7 + ringIndex * 9);
    const slice = sorted.slice(cursor, cursor + capacity);
    // Group nodes inside each shell by folder so colors form harmonious sectors.
    slice.sort((a, b) => a.folder.localeCompare(b.folder) || b.linkCount - a.linkCount);
    rings.push(slice);
    cursor += capacity;
    ringIndex += 1;
  }

  const step = 36;
  rings.forEach((ring, rIdx) => {
    if (rIdx === 0 && ring.length === 1) {
      positions.set(ring[0].id, { x: 0, y: 0 });
      return;
    }
    const radius = rIdx === 0 ? 18 : rIdx * step + 10;
    const angleOffset = (rIdx % 2) * (Math.PI / Math.max(ring.length, 1));
    ring.forEach((node, idx) => {
      const angle = (Math.PI * 2 * idx) / ring.length - Math.PI / 2 + angleOffset;
      positions.set(node.id, {
        x: Math.cos(angle) * radius,
        y: Math.sin(angle) * radius,
      });
    });
  });

  normalizePoints(positions, 110);
  return positions;
}

function computeClusterLayout(model: WikiGraph): Map<string, Point2D> {
  const positions = new Map<string, Point2D>();
  const groupsMap = new Map<string, WikiGraphNode[]>();
  for (const node of model.nodes) {
    const list = groupsMap.get(node.folder) ?? [];
    list.push(node);
    groupsMap.set(node.folder, list);
  }

  const groups = Array.from(groupsMap.entries())
    .map(([folder, items]) => ({
      folder,
      items: items.sort(
        (a, b) => b.linkCount - a.linkCount || a.label.localeCompare(b.label),
      ),
    }))
    .sort((a, b) => b.items.length - a.items.length || a.folder.localeCompare(b.folder));

  if (groups.length === 1) {
    placeSpiralCluster(groups[0].items, 0, 0, positions);
    normalizePoints(positions, 100);
    return positions;
  }

  // Estimate each cluster's bounding radius from its node count, then arrange clusters cleanly.
  const clusterRadii = groups.map((group) => Math.max(22, 13 * Math.sqrt(group.items.length) + 12));
  const totalCircumference = clusterRadii.reduce((sum, r) => sum + r * 2 + 24, 0);
  const orbitRadius = Math.max(68, totalCircumference / (Math.PI * 2));

  let angleCursor = -Math.PI / 2;
  groups.forEach((group, idx) => {
    const arcShare = (clusterRadii[idx] * 2 + 24) / totalCircumference;
    const centerAngle = angleCursor + arcShare * Math.PI;
    angleCursor += arcShare * Math.PI * 2;
    const cx = Math.cos(centerAngle) * orbitRadius;
    const cy = Math.sin(centerAngle) * orbitRadius;
    placeSpiralCluster(group.items, cx, cy, positions);
  });

  normalizePoints(positions, 115);
  return positions;
}

function computeHierarchyLayout(model: WikiGraph): Map<string, Point2D> {
  const positions = new Map<string, Point2D>();
  const nodeMap = new Map(model.nodes.map((node) => [node.id, node]));
  const adjacency = new Map<string, Set<string>>();
  for (const node of model.nodes) adjacency.set(node.id, new Set());
  for (const edge of model.edges) {
    adjacency.get(edge.source)?.add(edge.target);
    adjacency.get(edge.target)?.add(edge.source);
  }

  const linked = model.nodes.filter((node) => node.linkCount > 0);
  const isolated = model.nodes.filter((node) => node.linkCount === 0);

  // Discover connected components and layer each from its highest-centrality root.
  const visited = new Set<string>();
  const levelMap = new Map<string, number>();
  const parentMap = new Map<string, string[]>();

  const rootOrder = [...linked].sort(
    (a, b) =>
      b.incoming.length - a.incoming.length ||
      b.linkCount - a.linkCount ||
      a.id.localeCompare(b.id),
  );

  for (const candidate of rootOrder) {
    if (visited.has(candidate.id)) continue;
    visited.add(candidate.id);
    levelMap.set(candidate.id, 0);
    const queue: string[] = [candidate.id];

    while (queue.length > 0) {
      const currentId = queue.shift()!;
      const currentLevel = levelMap.get(currentId) ?? 0;
      const currentNode = nodeMap.get(currentId);
      // Prefer traversing outgoing references first, then remaining neighbors.
      const preferred = [
        ...(currentNode?.outgoing ?? []),
        ...Array.from(adjacency.get(currentId) ?? []),
      ];
      for (const nextId of preferred) {
        if (!nodeMap.has(nextId)) continue;
        if (visited.has(nextId)) {
          if ((levelMap.get(nextId) ?? 0) === currentLevel + 1) {
            const parents = parentMap.get(nextId) ?? [];
            parents.push(currentId);
            parentMap.set(nextId, parents);
          }
          continue;
        }
        visited.add(nextId);
        levelMap.set(nextId, currentLevel + 1);
        parentMap.set(nextId, [currentId]);
        queue.push(nextId);
      }
    }
  }

  const maxLinkedLevel = Math.max(0, ...levelMap.values());
  const rows = new Map<number, WikiGraphNode[]>();
  for (const node of linked) {
    const lv = levelMap.get(node.id) ?? 0;
    const row = rows.get(lv) ?? [];
    row.push(node);
    rows.set(lv, row);
  }

  // Place each row top-to-bottom; wrap very wide rows into neat sub-rows.
  const xById = new Map<string, number>();
  const maxPerRow = 14;
  const colSpacing = 28;
  const rowSpacing = 44;
  const subRowSpacing = 22;
  let yCursor = 0;

  const sortedLevels = Array.from(rows.keys()).sort((a, b) => a - b);
  for (const lv of sortedLevels) {
    const items = rows.get(lv) ?? [];
    items.sort((a, b) => {
      const avgParentX = (id: string) => {
        const parents = parentMap.get(id) ?? [];
        const xs = parents
          .map((pid) => xById.get(pid))
          .filter((v): v is number => v !== undefined);
        if (xs.length === 0) return 0;
        return xs.reduce((sum, v) => sum + v, 0) / xs.length;
      };
      const pxA = avgParentX(a.id);
      const pxB = avgParentX(b.id);
      if (Math.abs(pxA - pxB) > 1e-3) return pxA - pxB;
      return a.folder.localeCompare(b.folder) || b.linkCount - a.linkCount;
    });

    const chunks = chunkArray(items, maxPerRow);
    chunks.forEach((chunk, chunkIdx) => {
      const rowWidth = (chunk.length - 1) * colSpacing;
      const y = -(yCursor + chunkIdx * subRowSpacing);
      chunk.forEach((node, colIdx) => {
        const x = colIdx * colSpacing - rowWidth / 2;
        xById.set(node.id, x);
        positions.set(node.id, { x, y });
      });
    });
    yCursor += rowSpacing + Math.max(0, chunks.length - 1) * subRowSpacing;
  }

  // Place isolated nodes neatly in bottom row(s).
  if (isolated.length > 0) {
    const sortedIso = [...isolated].sort(
      (a, b) => a.folder.localeCompare(b.folder) || a.label.localeCompare(b.label),
    );
    const startY = linked.length > 0 ? yCursor + (maxLinkedLevel >= 0 ? 18 : 0) : 0;
    const chunks = chunkArray(sortedIso, maxPerRow);
    chunks.forEach((chunk, chunkIdx) => {
      const rowWidth = (chunk.length - 1) * colSpacing;
      const y = -(startY + chunkIdx * subRowSpacing);
      chunk.forEach((node, colIdx) => {
        const x = colIdx * colSpacing - rowWidth / 2;
        positions.set(node.id, { x, y });
      });
    });
  }

  normalizePoints(positions, 115);
  return positions;
}

function computeCircleLayout(model: WikiGraph): Map<string, Point2D> {
  const positions = new Map<string, Point2D>();
  const sorted = [...model.nodes].sort(
    (a, b) =>
      a.folder.localeCompare(b.folder) ||
      b.linkCount - a.linkCount ||
      a.label.localeCompare(b.label),
  );
  const radius = 100;
  sorted.forEach((node, index) => {
    const angle = (Math.PI * 2 * index) / sorted.length - Math.PI / 2;
    positions.set(node.id, {
      x: Math.cos(angle) * radius,
      y: Math.sin(angle) * radius,
    });
  });
  return positions;
}

function placeSpiralCluster(
  items: WikiGraphNode[],
  cx: number,
  cy: number,
  target: Map<string, Point2D>,
) {
  if (items.length === 1) {
    target.set(items[0].id, { x: cx, y: cy });
    return;
  }
  items.forEach((node, index) => {
    if (index === 0) {
      target.set(node.id, { x: cx, y: cy });
      return;
    }
    const radius = 12 * Math.sqrt(index);
    const angle = index * GOLDEN_ANGLE;
    target.set(node.id, {
      x: cx + Math.cos(angle) * radius,
      y: cy + Math.sin(angle) * radius,
    });
  });
}

function uniqueFolders(nodes: WikiGraphNode[]): string[] {
  return Array.from(new Set(nodes.map((node) => node.folder))).sort((a, b) => a.localeCompare(b));
}

function chunkArray<T>(items: T[], size: number): T[][] {
  const result: T[][] = [];
  for (let i = 0; i < items.length; i += size) {
    result.push(items.slice(i, i + size));
  }
  return result;
}

function normalizePoints(points: Map<string, Point2D>, targetRadius: number) {
  if (points.size === 0) return;
  let minX = Infinity;
  let maxX = -Infinity;
  let minY = Infinity;
  let maxY = -Infinity;
  for (const pt of points.values()) {
    minX = Math.min(minX, pt.x);
    maxX = Math.max(maxX, pt.x);
    minY = Math.min(minY, pt.y);
    maxY = Math.max(maxY, pt.y);
  }
  const cx = (minX + maxX) / 2;
  const cy = (minY + maxY) / 2;
  const halfSpan = Math.max((maxX - minX) / 2, (maxY - minY) / 2, 1e-4);
  const scale = targetRadius / halfSpan;
  for (const [id, pt] of points) {
    points.set(id, {
      x: (pt.x - cx) * scale,
      y: (pt.y - cy) * scale,
    });
  }
}
