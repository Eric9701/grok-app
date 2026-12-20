import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import Graph from "graphology";
import Sigma from "sigma";
import { IconMinimize, IconPlus, IconSideExpand } from "@/components/icons";
import { wikiGraphMatches, wikiGraphPages, wikiReadPages, type WikiGraphSummary, type WikiText } from "@/lib/api/wiki";
import { graphWindow, overview, PAGE_SIZE } from "./graphWindow";
import {
  buildWikiGraph,
  collectNeighborhood,
  findWikiGraphRelations,
  searchWikiGraph,
  wikiGraphEdgeKey,
  type WikiGraph as WikiGraphModel,
  type WikiGraphColor,
  type WikiGraphNeighborhood,
} from "./graph";
import {
  computeWikiGraphLayout,
  isWikiGraphLayoutMode,
  type Point2D,
  type WikiGraphLayoutMode,
} from "./graphLayout";
import {
  WikiGraphLegendBar,
  WikiGraphToolbar,
  wikiGraphFolderLabel,
  type WikiGraphLegendItem,
  type WikiGraphT,
} from "./WikiGraphControls";
import { WikiGraphInspector } from "./WikiGraphInspector";

const LAYOUT_STORAGE_KEY = "atlas.wikiGraph.layout";
const NODE_SCALE_STORAGE_KEY = "atlas.wikiGraph.nodeScale";
const NODE_SCALE_MIN = 0.5;
const NODE_SCALE_MAX = 2;
const layoutMemory = new Map<string, Map<string, Point2D>>();

function clampNodeScale(value: number): number {
  if (!Number.isFinite(value)) return 1;
  return Math.round(Math.min(NODE_SCALE_MAX, Math.max(NODE_SCALE_MIN, value)) * 10) / 10;
}

function readSavedNodeScale(): number {
  try {
    const raw = window.localStorage.getItem(NODE_SCALE_STORAGE_KEY);
    if (raw) return clampNodeScale(Number(raw));
  } catch {
    // Ignore storage failures in restricted contexts.
  }
  return 1;
}

function readSavedLayoutMode(): WikiGraphLayoutMode {
  try {
    const saved = window.localStorage.getItem(LAYOUT_STORAGE_KEY);
    if (saved && isWikiGraphLayoutMode(saved)) return saved;
  } catch {
    // Ignore storage failures in restricted contexts.
  }
  return "force";
}

type GraphPalette = Record<WikiGraphColor, string> & {
  label: string;
  edge: string;
  surface: string;
  border: string;
};

type RenderState = {
  palette: GraphPalette;
  nodeScale: number;
  hoveredId: string | null;
  selectedId: string;
  hopDepth: 1 | 2;
  activeNeighborhood: WikiGraphNeighborhood | null;
  searchMatchIds: ReadonlySet<string>;
  activeSearchId: string | null;
  relationPathNodeIds: ReadonlySet<string>;
  relationEndpointIds: ReadonlySet<string>;
  relationPathEdgeKeys: ReadonlySet<string>;
  relationCommonIds: ReadonlySet<string>;
  relationActive: boolean;
  hiddenFolders: ReadonlySet<string>;
  hideIsolated: boolean;
  nodeLinkCounts: ReadonlyMap<string, number>;
  nodeFolders: ReadonlyMap<string, string>;
};

export function WikiGraph({
  projectPath,
  pages,
  tr,
  onOpen,
}: {
  projectPath: string;
  pages: string[];
  tr: WikiGraphT;
  onOpen: (path: string) => void;
}) {
  const [rows, setRows] = useState<WikiText[] | WikiGraphSummary[] | null>(null);
  const [page, setPage] = useState(0);
  const [matches, setMatches] = useState<{query: string; paths: Set<string>} | null>(null);
  const [failed, setFailed] = useState(false);
  const [palette, setPalette] = useState<GraphPalette>(() => readGraphPalette());

  // Interactive exploration state
  const [layoutMode, setLayoutMode] = useState<WikiGraphLayoutMode>(() => readSavedLayoutMode());
  const [nodeScale, setNodeScale] = useState<number>(() => readSavedNodeScale());
  const [searchQuery, setSearchQuery] = useState("");
  const [activeSearchIndex, setActiveSearchIndex] = useState(0);
  const [selectedId, setSelectedId] = useState("");
  const [hoveredId, setHoveredId] = useState<string | null>(null);
  const [hopDepth, setHopDepth] = useState<1 | 2>(1);
  const [hiddenFolders, setHiddenFolders] = useState<Set<string>>(() => new Set());
  const [hideIsolated, setHideIsolated] = useState(false);

  // Relation finder state
  const [relationOpen, setRelationOpen] = useState(false);
  const [relationFromId, setRelationFromId] = useState("");
  const [relationToId, setRelationToId] = useState("");
  const [activePathIndex, setActivePathIndex] = useState(0);

  const canvasRef = useRef<HTMLDivElement>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const rendererRef = useRef<Sigma | null>(null);
  const graphRef = useRef<Graph | null>(null);
  const layoutAnimRef = useRef<number | null>(null);
  const onOpenRef = useRef(onOpen);
  onOpenRef.current = onOpen;

  const handleLayoutChange = useCallback((nextMode: WikiGraphLayoutMode) => {
    setLayoutMode(nextMode);
    try {
      window.localStorage.setItem(LAYOUT_STORAGE_KEY, nextMode);
    } catch {
      // Ignore storage failures.
    }
  }, []);

  const handleNodeScaleChange = useCallback((nextScale: number) => {
    const clamped = clampNodeScale(nextScale);
    setNodeScale(clamped);
    try {
      window.localStorage.setItem(NODE_SCALE_STORAGE_KEY, String(clamped));
    } catch {
      // Ignore storage failures.
    }
  }, []);

  // Watch theme switches so node labels & edges always match light/dark chrome.
  useEffect(() => {
    const sync = () => setPalette(readGraphPalette());
    sync();
    const observer = new MutationObserver(sync);
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme", "class", "style"],
    });
    return () => observer.disconnect();
  }, []);

  const wikiPages = useMemo(
    () =>
      pages
        .filter((path) => path.startsWith("wiki/") && path.endsWith(".md")),
    [pages],
  );
  const model = useMemo(() => buildWikiGraph(rows ?? []), [rows]);

  // Reset per-library transient selection when switching knowledge bases.
  useEffect(() => {
    setSearchQuery("");
    setPage(0);
    setMatches(null);
    setActiveSearchIndex(0);
    setSelectedId("");
    setHoveredId(null);
    setRelationFromId("");
    setRelationToId("");
    setActivePathIndex(0);
    setHiddenFolders(new Set());
    setHideIsolated(false);
  }, [projectPath]);

  useEffect(() => {
    let stop = false;
    setRows(null);
    setFailed(false);
    if (!projectPath) {
      setRows([]);
      return;
    }
    const load = async () => {
      try {
        return await wikiGraphPages(projectPath);
      } catch {
        const all: WikiText[] = [];
        for (let i = 0; !stop && i < wikiPages.length; i += 100) {
          all.push(...await wikiReadPages(projectPath, wikiPages.slice(i, i+100)));
        }
        return all;
      }
    };
    load()
      .then((loaded) => {
        if (!stop) setRows(loaded);
      })
      .catch(() => {
        if (!stop) setFailed(true);
      });
    return () => {
      stop = true;
    };
  }, [projectPath, wikiPages]);

  const nodeById = useMemo(
    () => new Map(model.nodes.map((node) => [node.id, node])),
    [model.nodes],
  );
  const nodeLinkCounts = useMemo(
    () => new Map(model.nodes.map((node) => [node.id, node.linkCount])),
    [model.nodes],
  );
  const nodeFolders = useMemo(
    () => new Map(model.nodes.map((node) => [node.id, node.folder])),
    [model.nodes],
  );

  // Drop stale selections if underlying pages change.
  useEffect(() => {
    if (selectedId && !nodeById.has(selectedId)) setSelectedId("");
    if (relationFromId && !nodeById.has(relationFromId)) setRelationFromId("");
    if (relationToId && !nodeById.has(relationToId)) setRelationToId("");
  }, [nodeById, relationFromId, relationToId, selectedId]);

  useEffect(() => {
    if (!searchQuery.trim() || !rows?.length || !("title" in rows[0])) return;
    let stop = false;
    const timer = window.setTimeout(() => {
      void wikiGraphMatches(projectPath, searchQuery).then(paths => {
        if (!stop) setMatches({ query: searchQuery, paths: new Set(paths) });
      }).catch(() => { if (!stop) setMatches(null); });
    }, 140);
    return () => { stop = true; window.clearTimeout(timer); };
  }, [projectPath, rows, searchQuery]);

  const searchHits = useMemo(
    () =>
      searchWikiGraph(model, searchQuery, {
        indexedPaths: matches?.query === searchQuery ? matches.paths : undefined,
        hiddenFolders,
        hideIsolated,
      }),
    [hiddenFolders, hideIsolated, model, searchQuery, matches],
  );

  useEffect(() => {
    setActiveSearchIndex(0);
  }, [searchQuery, hiddenFolders, hideIsolated]);

  const searchMatchIds = useMemo(
    () => new Set(searchHits.map((hit) => hit.node.id)),
    [searchHits],
  );

  const activeSearchId =
    searchHits.length > 0
      ? (searchHits[Math.min(activeSearchIndex, searchHits.length - 1)]?.node.id ?? null)
      : null;

  const relationResult = useMemo(() => {
    if (!relationFromId || !relationToId) return null;
    return findWikiGraphRelations(model, relationFromId, relationToId, {
      maxPaths: 3,
      maxDepth: 6,
    });
  }, [model, relationFromId, relationToId]);

  useEffect(() => {
    setActivePathIndex(0);
  }, [relationFromId, relationToId]);

  const activeRelationPath =
    relationResult?.paths[activePathIndex] ?? relationResult?.paths[0] ?? null;

  const relationPathNodeIds = useMemo(
    () => new Set(activeRelationPath?.nodeIds ?? []),
    [activeRelationPath],
  );
  const relationEndpointIds = useMemo(() => {
    const set = new Set<string>();
    if (relationFromId) set.add(relationFromId);
    if (relationToId) set.add(relationToId);
    return set;
  }, [relationFromId, relationToId]);
  const relationPathEdgeKeys = useMemo(() => {
    const keys = new Set<string>();
    if (activeRelationPath) {
      for (const step of activeRelationPath.steps) {
        keys.add(wikiGraphEdgeKey(step.from, step.to));
      }
    }
    return keys;
  }, [activeRelationPath]);
  const relationCommonIds = useMemo(
    () => new Set(relationResult?.commonNeighbors.map((node) => node.id) ?? []),
    [relationResult],
  );
  const relationActive = Boolean(relationFromId && relationToId);

  const selectedNeighborhood = useMemo(
    () => (selectedId ? collectNeighborhood(model, selectedId, hopDepth) : null),
    [hopDepth, model, selectedId],
  );
  const ordered = useMemo(() => overview(model.nodes.filter(n =>
    !hiddenFolders.has(n.folder) && !(hideIsolated && !n.linkCount))),
    [model, hiddenFolders, hideIsolated]);
  const pageCount = Math.max(1, Math.ceil(ordered.length / PAGE_SIZE));
  const currentPage = Math.min(page, pageCount - 1);
  const view = useMemo(() => {
    const pinned = new Set([...relationEndpointIds, ...relationPathNodeIds]);
    if (activeSearchId) pinned.add(activeSearchId);
    if (selectedId) pinned.add(selectedId);
    return graphWindow(model, ordered, currentPage, pinned, selectedNeighborhood?.distances.keys());
  }, [model, ordered, currentPage, relationEndpointIds, relationPathNodeIds, activeSearchId, selectedId, selectedNeighborhood]);
  const hoveredNeighborhood = useMemo(
    () => (hoveredId ? collectNeighborhood(view, hoveredId, 1) : null),
    [hoveredId, view],
  );
  const activeNeighborhood = hoveredNeighborhood ?? selectedNeighborhood;

  const renderStateRef = useRef<RenderState>({
    palette,
    nodeScale,
    hoveredId,
    selectedId,
    hopDepth,
    activeNeighborhood,
    searchMatchIds,
    activeSearchId,
    relationPathNodeIds,
    relationEndpointIds,
    relationPathEdgeKeys,
    relationCommonIds,
    relationActive,
    hiddenFolders,
    hideIsolated,
    nodeLinkCounts,
    nodeFolders,
  });

  renderStateRef.current = {
    palette,
    nodeScale,
    hoveredId,
    selectedId,
    hopDepth,
    activeNeighborhood,
    searchMatchIds,
    activeSearchId,
    relationPathNodeIds,
    relationEndpointIds,
    relationPathEdgeKeys,
    relationCommonIds,
    relationActive,
    hiddenFolders,
    hideIsolated,
    nodeLinkCounts,
    nodeFolders,
  };

  const ensureNodeVisible = useCallback(
    (nodeId: string) => {
      const node = nodeById.get(nodeId);
      if (!node) return;
      if (hiddenFolders.has(node.folder)) {
        setHiddenFolders((current) => {
          const next = new Set(current);
          next.delete(node.folder);
          return next;
        });
      }
      if (hideIsolated && node.linkCount === 0) {
        setHideIsolated(false);
      }
    },
    [hiddenFolders, hideIsolated, nodeById],
  );

  const focusNodeCamera = useCallback((nodeId: string) => {
    const renderer = rendererRef.current;
    if (!renderer) return;
    const display = renderer.getNodeDisplayData(nodeId);
    if (!display) return;
    const camera = renderer.getCamera();
    void camera.animate(
      {
        x: display.x,
        y: display.y,
        ratio: Math.min(camera.ratio, 0.42),
      },
      { duration: 280 },
    );
  }, []);

  const focusNodesCamera = useCallback((nodeIds: string[]) => {
    const renderer = rendererRef.current;
    if (!renderer || nodeIds.length === 0) return;
    if (nodeIds.length === 1) {
      focusNodeCamera(nodeIds[0]);
      return;
    }
    let minX = Infinity;
    let maxX = -Infinity;
    let minY = Infinity;
    let maxY = -Infinity;
    let count = 0;
    for (const id of nodeIds) {
      const display = renderer.getNodeDisplayData(id);
      if (!display) continue;
      minX = Math.min(minX, display.x);
      maxX = Math.max(maxX, display.x);
      minY = Math.min(minY, display.y);
      maxY = Math.max(maxY, display.y);
      count += 1;
    }
    if (count === 0) return;
    const span = Math.max(maxX - minX, maxY - minY, 0.14);
    const ratio = Math.min(1.15, Math.max(0.26, span * 1.9));
    void renderer.getCamera().animate(
      {
        x: (minX + maxX) / 2,
        y: (minY + maxY) / 2,
        ratio,
      },
      { duration: 320 },
    );
  }, [focusNodeCamera]);

  const selectNode = useCallback(
    (nodeId: string, focusCamera = true) => {
      ensureNodeVisible(nodeId);
      setSelectedId(nodeId);
      const hitIndex = searchHits.findIndex((hit) => hit.node.id === nodeId);
      if (hitIndex >= 0) setActiveSearchIndex(hitIndex);
      if (focusCamera) focusNodeCamera(nodeId);
    },
    [ensureNodeVisible, focusNodeCamera, searchHits],
  );

  // Auto-frame the active relation path whenever a path is found or switched.
  useEffect(() => {
    if (!relationActive) return;
    if (activeRelationPath && activeRelationPath.nodeIds.length > 0) {
      focusNodesCamera(activeRelationPath.nodeIds);
    } else if (relationFromId && relationToId) {
      focusNodesCamera([relationFromId, relationToId]);
    }
  }, [activeRelationPath, focusNodesCamera, relationActive, relationFromId, relationToId]);

  const coords = useLayoutCoordinates(view, layoutMode, projectPath);

  // Build Sigma instance once per graph topology change; visual state updates only refresh().
  useEffect(() => {
    const host = canvasRef.current;
    if (!host || failed || view.nodes.length === 0) return;
    const graph = new Graph();
    const initialPalette = renderStateRef.current.palette;
    const initial = computeWikiGraphLayout(view, "cluster");
    for (const node of view.nodes) {
      const pt = initial.get(node.id) ?? { x: 0, y: 0 };
      graph.addNode(node.id, {
        x: pt.x,
        y: pt.y,
        size: 3.4 + Math.min(7.5, Math.sqrt(node.linkCount) * 1.15),
        label: node.label,
        color: initialPalette[node.color],
        labelColor: initialPalette.label,
        pagePath: node.path,
        colorKey: node.color,
      });
    }
    for (const edge of view.edges) {
      if (!graph.hasNode(edge.source) || !graph.hasNode(edge.target)) continue;
      graph.addEdge(edge.source, edge.target, {
        size: Math.min(2.2, 0.55 + edge.weight / 6),
        color: initialPalette.edge,
      });
    }
    graphRef.current = graph;

    const isNodeHidden = (nodeId: string, state: RenderState): boolean => {
      if (nodeId === state.selectedId || state.relationEndpointIds.has(nodeId)) return false;
      if (state.relationPathNodeIds.has(nodeId)) return false;
      const folder = state.nodeFolders.get(nodeId) ?? "";
      if (state.hiddenFolders.has(folder)) return true;
      if (state.hideIsolated && (state.nodeLinkCounts.get(nodeId) ?? 0) === 0) return true;
      return false;
    };

    let renderer: Sigma | null = null;
    try {
      renderer = new Sigma(graph, host, {
        settings: {
          allowInvalidContainer: true,
          itemSizesReference: "screen",
          minEdgeThickness: 0.7,
          enableNodeDrag: true,
          labelDensity: 0.14,
          labelGridCellSize: 130,
          labelRenderedSizeThreshold: 3.8,
          stagePadding: 44,
        },
        nodeReducer: (node, data) => {
          const state = renderStateRef.current;
          const colorKey = graph.getNodeAttribute(node, "colorKey") as WikiGraphColor | undefined;
          const baseColor = colorKey ? state.palette[colorKey] : data.color;
          const scaledSize = data.size * state.nodeScale;
          const base = {
            size: scaledSize,
            color: baseColor,
            labelColor: state.palette.label,
            cursor: "pointer",
            backdropColor: state.palette.surface,
            backdropBorderColor: baseColor,
            backdropBorderWidth: 1.5,
            backdropCornerRadius: 6,
            backdropPadding: 4,
          };

          if (isNodeHidden(node, state)) {
            return { ...base, visibility: "hidden", labelVisibility: "hidden" };
          }

          // 1. Relation path highlight takes top visual priority when two nodes are compared.
          if (state.relationActive) {
            if (state.relationEndpointIds.has(node)) {
              return {
                ...base,
                opacity: 1,
                labelVisibility: "visible",
                highlighted: true,
                backdropVisibility: "visible",
                backdropBorderColor: state.palette.accent,
                zIndex: 5,
                size: scaledSize * 1.5,
              };
            }
            if (state.relationPathNodeIds.has(node)) {
              return {
                ...base,
                opacity: 1,
                labelVisibility: "visible",
                backdropVisibility: "visible",
                backdropBorderColor: state.palette.accent,
                zIndex: 4,
                size: scaledSize * 1.32,
              };
            }
            if (state.relationCommonIds.has(node)) {
              return {
                ...base,
                opacity: 0.92,
                labelVisibility: "visible",
                zIndex: 2,
                size: scaledSize * 1.15,
              };
            }
            if (node === state.hoveredId || node === state.selectedId) {
              return {
                ...base,
                opacity: 0.95,
                labelVisibility: "visible",
                zIndex: 3,
                size: scaledSize * 1.25,
              };
            }
            return { ...base, opacity: 0.12, labelVisibility: "hidden", zIndex: 0 };
          }

          // 2. Search highlight
          if (state.searchMatchIds.size > 0) {
            if (node === state.activeSearchId || node === state.selectedId) {
              return {
                ...base,
                opacity: 1,
                labelVisibility: "visible",
                highlighted: true,
                backdropVisibility: "visible",
                zIndex: 4,
                size: scaledSize * 1.5,
              };
            }
            if (state.searchMatchIds.has(node)) {
              return {
                ...base,
                opacity: 1,
                labelVisibility: "visible",
                zIndex: 3,
                size: scaledSize * 1.28,
              };
            }
            if (node === state.hoveredId) {
              return {
                ...base,
                opacity: 0.9,
                labelVisibility: "visible",
                zIndex: 2,
                size: scaledSize * 1.2,
              };
            }
            return { ...base, opacity: 0.14, labelVisibility: "hidden", zIndex: 0 };
          }

          // 3. Hover or selected neighborhood focus
          const neighborhood = state.activeNeighborhood;
          if (neighborhood) {
            const dist = neighborhood.distances.get(node);
            if (dist === 0) {
              return {
                ...base,
                opacity: 1,
                labelVisibility: "visible",
                highlighted: true,
                backdropVisibility: "visible",
                zIndex: 4,
                size: scaledSize * 1.45,
              };
            }
            if (dist === 1) {
              return {
                ...base,
                opacity: 1,
                labelVisibility: "visible",
                zIndex: 2,
                size: scaledSize * 1.2,
              };
            }
            if (dist === 2) {
              return {
                ...base,
                opacity: 0.72,
                labelVisibility: "auto",
                zIndex: 1,
                size: scaledSize * 1.05,
              };
            }
            return { ...base, opacity: 0.12, labelVisibility: "hidden", zIndex: 0 };
          }

          return base;
        },
        edgeReducer: (edge, data) => {
          const state = renderStateRef.current;
          const source = graph.source(edge);
          const target = graph.target(edge);
          if (isNodeHidden(source, state) || isNodeHidden(target, state)) {
            return { visibility: "hidden" };
          }
          const key = wikiGraphEdgeKey(source, target);

          if (state.relationActive) {
            if (state.relationPathEdgeKeys.has(key)) {
              return {
                opacity: 1,
                size: Math.max(data.size, 3.2),
                color: state.palette.accent,
                zIndex: 3,
              };
            }
            if (
              (state.relationCommonIds.has(source) && state.relationEndpointIds.has(target)) ||
              (state.relationCommonIds.has(target) && state.relationEndpointIds.has(source))
            ) {
              return {
                opacity: 0.55,
                size: Math.max(data.size, 1.6),
                color: state.palette.info,
                zIndex: 1,
              };
            }
            return { opacity: 0.04, color: state.palette.edge, zIndex: 0 };
          }

          if (state.searchMatchIds.size > 0) {
            if (state.searchMatchIds.has(source) && state.searchMatchIds.has(target)) {
              return {
                opacity: 0.85,
                size: Math.max(data.size, 2),
                color: state.palette.accent,
                zIndex: 2,
              };
            }
            return { opacity: 0.06, color: state.palette.edge, zIndex: 0 };
          }

          const neighborhood = state.activeNeighborhood;
          if (neighborhood) {
            if (neighborhood.edgeKeys.has(key)) {
              const focusId = neighborhood.focus.id;
              const isDirect = source === focusId || target === focusId;
              const focusColorKey = graph.getNodeAttribute(focusId, "colorKey") as
                | WikiGraphColor
                | undefined;
              const focusColor = focusColorKey ? state.palette[focusColorKey] : state.palette.accent;
              return {
                opacity: isDirect ? 0.95 : 0.42,
                size: isDirect ? Math.max(data.size, 2.2) : Math.max(data.size, 1.2),
                color: isDirect ? focusColor : state.palette.edge,
                zIndex: isDirect ? 2 : 1,
              };
            }
            return { opacity: 0.05, color: state.palette.edge, zIndex: 0 };
          }

          return { opacity: 0.42, color: state.palette.edge, zIndex: 0 };
        },
      });

      renderer.on("enterNode", ({ node }) => setHoveredId(node));
      renderer.on("enterNodeLabel", ({ node }) => setHoveredId(node));
      renderer.on("leaveNode", () => setHoveredId((cur) => (cur ? null : cur)));
      renderer.on("leaveNodeLabel", () => setHoveredId((cur) => (cur ? null : cur)));
      renderer.on("clickNode", ({ node }) => {
        setSelectedId(node);
      });
      renderer.on("doubleClickNode", (event) => {
        event.preventSigmaDefault();
        const path = graph.getNodeAttribute(event.node, "pagePath");
        if (typeof path === "string") onOpenRef.current(path);
      });
      renderer.on("clickStage", () => {
        setSelectedId("");
      });
      renderer.on("webglContextLost", () => setFailed(true));
      rendererRef.current = renderer;
    } catch {
      setFailed(true);
    }

    return () => {
      if (layoutAnimRef.current !== null) {
        cancelAnimationFrame(layoutAnimRef.current);
        layoutAnimRef.current = null;
      }
      renderer?.kill();
      if (rendererRef.current === renderer) rendererRef.current = null;
      if (graphRef.current === graph) graphRef.current = null;
    };
  }, [failed, view, projectPath]);

  // Smoothly animate nodes to their new positions whenever the user switches layout mode.
  useEffect(() => {
    const graph = graphRef.current;
    const renderer = rendererRef.current;
    if (!graph || !renderer || !coords) return;
    const targetCoords = coords;
    if (layoutAnimRef.current !== null) {
      cancelAnimationFrame(layoutAnimRef.current);
      layoutAnimRef.current = null;
    }

    const startCoords = new Map<string, Point2D>();
    let moved = false;
    graph.forEachNode((id, attrs) => {
      const sx = typeof attrs.x === "number" ? attrs.x : 0;
      const sy = typeof attrs.y === "number" ? attrs.y : 0;
      const dst = targetCoords.get(id);
      if (dst && (Math.abs(dst.x - sx) > 0.01 || Math.abs(dst.y - sy) > 0.01)) {
        moved = true;
      }
      startCoords.set(id, { x: sx, y: sy });
    });

    if (!moved) return;

    const duration = 260;
    const startTime = typeof performance !== "undefined" ? performance.now() : 0;

    if (view !== model || typeof requestAnimationFrame !== "function") {
      for (const [id, dst] of targetCoords) {
        if (graph.hasNode(id)) graph.mergeNodeAttributes(id, dst);
      }
      renderer.refresh();
      void renderer.getCamera().reset({ duration: 240 });
      return;
    }

    const step = (now: number) => {
      const raw = Math.min(1, Math.max(0, (now - startTime) / duration));
      const eased = 1 - Math.pow(1 - raw, 3);
      for (const [id, dst] of targetCoords) {
        if (!graph.hasNode(id)) continue;
        const src = startCoords.get(id) ?? dst;
        graph.mergeNodeAttributes(id, {
          x: src.x + (dst.x - src.x) * eased,
          y: src.y + (dst.y - src.y) * eased,
        });
      }
      renderer.refresh();
      if (raw < 1) {
        layoutAnimRef.current = requestAnimationFrame(step);
      } else {
        layoutAnimRef.current = null;
      }
    };

    layoutAnimRef.current = requestAnimationFrame(step);
    void renderer.getCamera().reset({ duration: 280 });
  }, [coords, view, model]);

  useEffect(() => {
    if (model === view) return;
    if (activeRelationPath) focusNodesCamera(activeRelationPath.nodeIds);
    else if (selectedId || activeSearchId) focusNodeCamera(selectedId || activeSearchId!);
  }, [coords, view, model, activeRelationPath, selectedId, activeSearchId, focusNodeCamera, focusNodesCamera]);

  // Refresh renderer whenever any interactive state or theme palette changes.
  useEffect(() => {
    rendererRef.current?.refresh();
  }, [
    palette,
    nodeScale,
    hoveredId,
    selectedId,
    hopDepth,
    activeNeighborhood,
    searchMatchIds,
    activeSearchId,
    relationPathNodeIds,
    relationEndpointIds,
    relationPathEdgeKeys,
    relationCommonIds,
    relationActive,
    hiddenFolders,
    hideIsolated,
  ]);

  // Keyboard shortcuts inside graph view ("/" or Ctrl/Cmd+K focuses quick search, Esc clears focus).
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      const inEditable =
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.isContentEditable);

      if ((event.key === "k" || event.key === "K") && (event.metaKey || event.ctrlKey)) {
        event.preventDefault();
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
        return;
      }
      if (event.key === "/" && !inEditable && !event.metaKey && !event.ctrlKey && !event.altKey) {
        event.preventDefault();
        searchInputRef.current?.focus();
        return;
      }
      if (event.key === "Escape" && !inEditable) {
        if (selectedId) setSelectedId("");
        else if (relationOpen) setRelationOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [relationOpen, selectedId]);

  const legend = useMemo<WikiGraphLegendItem[]>(() => {
    const counts = new Map<string, { color: WikiGraphColor; count: number }>();
    for (const node of model.nodes) {
      const entry = counts.get(node.folder);
      if (entry) entry.count += 1;
      else counts.set(node.folder, { color: node.color, count: 1 });
    }
    return Array.from(counts.entries())
      .map(([folder, info]) => ({
        folder,
        color: palette[info.color],
        label: wikiGraphFolderLabel(folder, tr),
        count: info.count,
      }))
      .sort((a, b) => b.count - a.count || a.label.localeCompare(b.label));
  }, [model.nodes, palette, tr]);

  const isolatedCount = useMemo(
    () => model.nodes.filter((node) => node.linkCount === 0).length,
    [model.nodes],
  );

  const { visibleNodeCount, visibleEdgeCount } = useMemo(() => {
    const visibleIds = new Set<string>();
    for (const node of view.nodes) {
      const forceKeep =
        node.id === selectedId ||
        relationEndpointIds.has(node.id) ||
        relationPathNodeIds.has(node.id);
      if (!forceKeep) {
        if (hiddenFolders.has(node.folder)) continue;
        if (hideIsolated && node.linkCount === 0) continue;
      }
      visibleIds.add(node.id);
    }
    let edges = 0;
    for (const edge of view.edges) {
      if (visibleIds.has(edge.source) && visibleIds.has(edge.target)) edges += 1;
    }
    return { visibleNodeCount: visibleIds.size, visibleEdgeCount: edges };
  }, [
    hiddenFolders,
    hideIsolated,
    view,
    relationEndpointIds,
    relationPathNodeIds,
    selectedId,
  ]);

  const zoom = (direction: "in" | "out" | "fit") => {
    const camera = rendererRef.current?.getCamera();
    if (!camera) return;
    if (direction === "in") void camera.zoomIn({ duration: 180 });
    else if (direction === "out") void camera.zoomOut({ duration: 180 });
    else void camera.reset({ duration: 240 });
  };

  const handleSearchStep = (delta: -1 | 1) => {
    if (searchHits.length === 0) return;
    const nextIndex = (activeSearchIndex + delta + searchHits.length) % searchHits.length;
    setActiveSearchIndex(nextIndex);
    const target = searchHits[nextIndex];
    if (target) {
      selectNode(target.node.id, true);
    }
  };

  const handleToggleFolder = (folder: string) => {
    setHiddenFolders((current) => {
      const next = new Set(current);
      if (next.has(folder)) next.delete(folder);
      else next.add(folder);
      return next;
    });
  };

  const handleResetFilters = () => {
    setHiddenFolders(new Set());
    setHideIsolated(false);
  };

  const hasGraph = !failed && model.nodes.length > 0;
  const inspectorOpen = hasGraph && selectedNeighborhood !== null;

  return (
    <div ref={rootRef} className={"wiki-graph" + (inspectorOpen ? " has-inspector" : "")}>
      {rows === null && !failed ? <p className="wiki-graph__note">{tr("wiki.loading")}</p> : null}
      {failed ? <p className="wiki-graph__note">{tr("wiki.graphFailed")}</p> : null}
      {!failed && rows !== null && model.nodes.length === 0 ? (
        <p className="wiki-graph__note">{tr("wiki.graphEmpty")}</p>
      ) : null}

      {hasGraph ? (
        <>
          <WikiGraphToolbar
            graph={model}
            layoutMode={layoutMode}
            nodeScale={nodeScale}
            searchQuery={searchQuery}
            searchHits={searchHits}
            activeSearchIndex={activeSearchIndex}
            relationOpen={relationOpen}
            relationFromId={relationFromId}
            relationToId={relationToId}
            relationResult={relationResult}
            activePathIndex={activePathIndex}
            hideIsolated={hideIsolated}
            isolatedCount={isolatedCount}
            colors={palette}
            tr={tr}
            searchInputRef={searchInputRef}
            onLayoutChange={handleLayoutChange}
            onNodeScaleChange={handleNodeScaleChange}
            onSearchChange={setSearchQuery}
            onSearchStep={handleSearchStep}
            onSelectNode={(id, focusCamera = true) => selectNode(id, focusCamera)}
            onOpenPage={onOpen}
            onToggleRelation={() => setRelationOpen((open) => !open)}
            onSetRelationFrom={(id) => {
              if (id) ensureNodeVisible(id);
              setRelationFromId(id);
              if (id) setRelationOpen(true);
            }}
            onSetRelationTo={(id) => {
              if (id) ensureNodeVisible(id);
              setRelationToId(id);
              if (id) setRelationOpen(true);
            }}
            onSwapRelation={() => {
              setRelationFromId(relationToId);
              setRelationToId(relationFromId);
            }}
            onClearRelation={() => {
              setRelationFromId("");
              setRelationToId("");
              setActivePathIndex(0);
            }}
            onSelectPathIndex={setActivePathIndex}
            onToggleHideIsolated={() => setHideIsolated((value) => !value)}
          />

          <div
            className="wiki-graph__tools"
            onMouseDown={(event) => event.stopPropagation()}
          >
            <button
              type="button"
              className="wiki-graph__tool-btn"
              aria-label={tr("wiki.graphZoomIn")}
              title={tr("wiki.graphZoomIn")}
              onClick={() => zoom("in")}
            >
              <IconPlus size={14} />
            </button>
            <button
              type="button"
              className="wiki-graph__tool-btn"
              aria-label={tr("wiki.graphZoomOut")}
              title={tr("wiki.graphZoomOut")}
              onClick={() => zoom("out")}
            >
              <IconMinimize size={14} />
            </button>
            <button
              type="button"
              className="wiki-graph__tool-btn wiki-graph__tool-btn--text"
              title={tr("wiki.graphFit")}
              onClick={() => zoom("fit")}
            >
              <IconSideExpand size={13} />
              <span>{tr("wiki.graphFit")}</span>
            </button>
          </div>

          {model.edges.length === 0 ? (
            <p className="wiki-graph__banner">{tr("wiki.graphEmpty")}</p>
          ) : null}

          {selectedNeighborhood ? (
            <WikiGraphInspector
              neighborhood={selectedNeighborhood}
              hopDepth={hopDepth}
              relationFromId={relationFromId}
              colors={palette}
              tr={tr}
              onChangeHopDepth={setHopDepth}
              onSelectNode={(id) => selectNode(id, true)}
              onHoverNode={setHoveredId}
              onFocusNode={focusNodeCamera}
              onOpenPage={onOpen}
              onSetAsStart={(id) => {
                setRelationFromId(id);
                setRelationOpen(true);
              }}
              onSetAsTarget={(id) => {
                setRelationToId(id);
                setRelationOpen(true);
              }}
              onClose={() => setSelectedId("")}
            />
          ) : null}

          <WikiGraphLegendBar
            page={currentPage}
            pageCount={pageCount}
            totalNodes={model.nodes.length}
            totalEdges={model.edges.length}
            onPage={(next) => { setPage(next); setSelectedId(""); setHoveredId(null); }}
            legend={legend}
            hiddenFolders={hiddenFolders}
            hideIsolated={hideIsolated}
            visibleNodeCount={visibleNodeCount}
            visibleEdgeCount={visibleEdgeCount}
            tr={tr}
            onToggleFolder={handleToggleFolder}
            onResetFilters={handleResetFilters}
          />
        </>
      ) : null}

      <div ref={canvasRef} className="wiki-graph__canvas" />
    </div>
  );
}

function useLayoutCoordinates(
  model: WikiGraphModel,
  mode: WikiGraphLayoutMode,
  projectPath: string,
): Map<string, Point2D> | null {
  const [result, setResult] = useState<{key: string; points: Map<string, Point2D>} | null>(null);
  const key = useMemo(() => JSON.stringify([projectPath, mode,
    model.nodes.map(n => [n.id,n.linkCount]), model.edges.map(e => [e.source,e.target,e.weight])]),
    [model, mode, projectPath]);
  useEffect(() => {
    if (!model.nodes.length) return;
    const save = (points: Map<string, Point2D>) => {
      if (layoutMemory.size >= 12) layoutMemory.delete(layoutMemory.keys().next().value!);
      layoutMemory.set(key, points);
      setResult({key, points});
    };
    const cached = layoutMemory.get(key);
    if (cached) { setResult({key,points:cached}); return; }
    if (mode === "force" && typeof Worker !== "undefined") {
      try {
        const worker = new Worker(new URL("./graphLayout.worker.ts", import.meta.url), {type:"module"});
        worker.onmessage = event => { worker.terminate(); save(event.data); };
        worker.onerror = () => { worker.terminate(); save(computeWikiGraphLayout(model,"cluster")); };
        worker.postMessage(model);
        return () => worker.terminate();
      } catch { /* Restricted WebViews may disable workers. */ }
    }
    save(computeWikiGraphLayout(model, mode === "force" && model.nodes.length > 150 ? "cluster" : mode));
  }, [key, model, mode]);
  return result?.key === key ? result.points : null;
}

function readGraphPalette(): GraphPalette {
  const style = getComputedStyle(document.documentElement);
  const read = (name: string, fallback: string) => style.getPropertyValue(name).trim() || fallback;
  return {
    warning: read("--warning", "#f0993d"),
    info: read("--info", "#6cb6ff"),
    accent: read("--accent", "#8aa4ff"),
    success: read("--success", "#3ecf8e"),
    danger: read("--danger", "#f07178"),
    muted: read("--text-tertiary", "#8b949e"),
    label: read("--text-primary", "#e6e8ec"),
    edge: read("--text-tertiary", "#7a828e"),
    surface: read("--bg-elevated", "#1a1a1a"),
    border: read("--border-strong", "rgba(255, 255, 255, 0.14)"),
  };
}
