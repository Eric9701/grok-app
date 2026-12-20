import { useEffect, useMemo, useRef, useState } from "react";
import { Select, type SelectOption } from "@/components/Select";
import {
  IconChevronDown,
  IconChevronUp,
  IconClose,
  IconExternalLink,
  IconLink,
  IconSearch,
  IconSwitch,
} from "@/components/icons";
import type { MessageKey, Vars } from "@/i18n";
import {
  searchWikiGraph,
  type WikiGraph,
  type WikiGraphColor,
  type WikiGraphEdgeDirection,
  type WikiGraphNode,
  type WikiGraphRelationResult,
  type WikiGraphSearchHit,
} from "./graph";
import {
  isWikiGraphLayoutMode,
  WIKI_GRAPH_LAYOUT_MODES,
  type WikiGraphLayoutMode,
} from "./graphLayout";

export type WikiGraphT = (key: MessageKey, vars?: Vars) => string;

const KIND_KEY: Record<string, MessageKey> = {
  overview: "wiki.kind.overview",
  entities: "wiki.kind.entities",
  concepts: "wiki.kind.concepts",
  sources: "wiki.kind.sources",
  queries: "wiki.kind.queries",
  comparisons: "wiki.kind.comparisons",
  synthesis: "wiki.kind.synthesis",
  thesis: "wiki.kind.thesis",
  characters: "wiki.kind.characters",
  themes: "wiki.kind.themes",
  plot: "wiki.kind.plot",
  goals: "wiki.kind.goals",
  habits: "wiki.kind.habits",
  reflections: "wiki.kind.reflections",
  meetings: "wiki.kind.meetings",
  decisions: "wiki.kind.decisions",
  projects: "wiki.kind.projects",
  stakeholders: "wiki.kind.stakeholders",
};

export function wikiGraphFolderLabel(folder: string, tr: WikiGraphT): string {
  if (!folder) return tr("wiki.graphOther");
  const key = KIND_KEY[folder];
  return key ? tr(key) : folder;
}

export type WikiGraphLegendItem = {
  folder: string;
  color: string;
  label: string;
  count: number;
};

function directionGlyph(direction: WikiGraphEdgeDirection): string {
  if (direction === "mutual") return "↔";
  if (direction === "forward") return "→";
  return "←";
}

function NodePicker({
  label,
  placeholder,
  nodes,
  graph,
  valueId,
  colors,
  tr,
  onSelect,
  onClear,
}: {
  label: string;
  placeholder: string;
  nodes: WikiGraphNode[];
  graph: WikiGraph;
  valueId: string;
  colors: Record<WikiGraphColor, string>;
  tr: WikiGraphT;
  onSelect: (id: string) => void;
  onClear: () => void;
}) {
  const selected = useMemo(
    () => nodes.find((node) => node.id === valueId) ?? null,
    [nodes, valueId],
  );
  const [draft, setDraft] = useState("");
  const [open, setOpen] = useState(false);
  const [activeIndex, setActiveIndex] = useState(0);
  const boxRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setDraft(selected?.label ?? "");
  }, [selected?.id, selected?.label]);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: MouseEvent) => {
      if (!boxRef.current?.contains(event.target as Node)) {
        setOpen(false);
        setDraft(selected?.label ?? "");
      }
    };
    window.addEventListener("mousedown", onPointerDown);
    return () => window.removeEventListener("mousedown", onPointerDown);
  }, [open, selected?.label]);

  const options = useMemo(() => {
    const trimmed = draft.trim();
    if (!trimmed || (selected && trimmed === selected.label)) {
      return [...nodes]
        .sort((a, b) => b.linkCount - a.linkCount || a.label.localeCompare(b.label))
        .slice(0, 12);
    }
    return searchWikiGraph(graph, trimmed, { limit: 12 }).map((hit) => hit.node);
  }, [draft, graph, nodes, selected]);

  useEffect(() => {
    setActiveIndex(0);
  }, [draft, open]);

  const commit = (node: WikiGraphNode) => {
    onSelect(node.id);
    setDraft(node.label);
    setOpen(false);
  };

  return (
    <div ref={boxRef} className="wiki-graph__picker">
      <label className="wiki-graph__picker-label">
        <span>{label}</span>
        <div className="wiki-graph__picker-field">
          {selected ? (
            <span
              className="wiki-graph__swatch"
              style={{ background: colors[selected.color] }}
              aria-hidden
            />
          ) : null}
          <input
            type="text"
            className="wiki-graph__picker-input"
            value={draft}
            placeholder={placeholder}
            spellCheck={false}
            role="combobox"
            aria-expanded={open}
            aria-autocomplete="list"
            onFocus={() => setOpen(true)}
            onChange={(event) => {
              setDraft(event.target.value);
              setOpen(true);
              if (!event.target.value.trim() && valueId) {
                onClear();
              }
            }}
            onKeyDown={(event) => {
              if (event.key === "ArrowDown") {
                event.preventDefault();
                setOpen(true);
                setActiveIndex((idx) => (options.length ? (idx + 1) % options.length : 0));
              } else if (event.key === "ArrowUp") {
                event.preventDefault();
                setOpen(true);
                setActiveIndex((idx) =>
                  options.length ? (idx - 1 + options.length) % options.length : 0,
                );
              } else if (event.key === "Enter" && open && options[activeIndex]) {
                event.preventDefault();
                commit(options[activeIndex]);
              } else if (event.key === "Escape") {
                event.preventDefault();
                setOpen(false);
                setDraft(selected?.label ?? "");
              }
            }}
          />
          {valueId ? (
            <button
              type="button"
              className="wiki-graph__icon-btn"
              aria-label={tr("wiki.graphRelationClear")}
              onClick={() => {
                onClear();
                setDraft("");
                setOpen(false);
              }}
            >
              <IconClose size={13} />
            </button>
          ) : null}
        </div>
      </label>
      {open ? (
        <ul
          className="wiki-graph__dropdown"
          role="listbox"
          aria-label={label}
          onMouseDown={(event) => event.stopPropagation()}
        >
          {options.length === 0 ? (
            <li className="wiki-graph__dropdown-empty">{tr("wiki.graphSearchEmpty")}</li>
          ) : (
            options.map((node, index) => (
              <li key={node.id} role="option" aria-selected={node.id === valueId}>
                <button
                  type="button"
                  className={
                    "wiki-graph__dropdown-item" +
                    (index === activeIndex ? " is-active" : "") +
                    (node.id === valueId ? " is-selected" : "")
                  }
                  onMouseEnter={() => setActiveIndex(index)}
                  onClick={() => commit(node)}
                >
                  <span
                    className="wiki-graph__swatch"
                    style={{ background: colors[node.color] }}
                    aria-hidden
                  />
                  <span className="wiki-graph__dropdown-main">
                    <span className="wiki-graph__dropdown-title">{node.label}</span>
                    <span className="wiki-graph__dropdown-sub">{node.id}</span>
                  </span>
                  <span className="wiki-graph__dropdown-deg">{node.linkCount}</span>
                </button>
              </li>
            ))
          )}
        </ul>
      ) : null}
    </div>
  );
}

const LAYOUT_LABEL_KEY: Record<WikiGraphLayoutMode, MessageKey> = {
  force: "wiki.graphLayoutForce",
  radial: "wiki.graphLayoutRadial",
  cluster: "wiki.graphLayoutCluster",
  hierarchy: "wiki.graphLayoutHierarchy",
  circle: "wiki.graphLayoutCircle",
};

export function WikiGraphToolbar({
  graph,
  layoutMode,
  nodeScale,
  searchQuery,
  searchHits,
  activeSearchIndex,
  relationOpen,
  relationFromId,
  relationToId,
  relationResult,
  activePathIndex,
  hideIsolated,
  isolatedCount,
  colors,
  tr,
  searchInputRef,
  onLayoutChange,
  onNodeScaleChange,
  onSearchChange,
  onSearchStep,
  onSelectNode,
  onOpenPage,
  onToggleRelation,
  onSetRelationFrom,
  onSetRelationTo,
  onSwapRelation,
  onClearRelation,
  onSelectPathIndex,
  onToggleHideIsolated,
}: {
  graph: WikiGraph;
  layoutMode: WikiGraphLayoutMode;
  nodeScale: number;
  searchQuery: string;
  searchHits: WikiGraphSearchHit[];
  activeSearchIndex: number;
  relationOpen: boolean;
  relationFromId: string;
  relationToId: string;
  relationResult: WikiGraphRelationResult | null;
  activePathIndex: number;
  hideIsolated: boolean;
  isolatedCount: number;
  colors: Record<WikiGraphColor, string>;
  tr: WikiGraphT;
  searchInputRef: React.RefObject<HTMLInputElement | null>;
  onLayoutChange: (mode: WikiGraphLayoutMode) => void;
  onNodeScaleChange: (scale: number) => void;
  onSearchChange: (value: string) => void;
  onSearchStep: (delta: -1 | 1) => void;
  onSelectNode: (id: string, focusCamera?: boolean) => void;
  onOpenPage: (path: string) => void;
  onToggleRelation: () => void;
  onSetRelationFrom: (id: string) => void;
  onSetRelationTo: (id: string) => void;
  onSwapRelation: () => void;
  onClearRelation: () => void;
  onSelectPathIndex: (index: number) => void;
  onToggleHideIsolated: () => void;
}) {
  const [searchFocused, setSearchFocused] = useState(false);
  const [listIndex, setListIndex] = useState(0);
  const searchBoxRef = useRef<HTMLDivElement>(null);

  const layoutOptions = useMemo<SelectOption[]>(
    () =>
      WIKI_GRAPH_LAYOUT_MODES.map((mode) => ({
        value: mode,
        label: tr(LAYOUT_LABEL_KEY[mode]),
      })),
    [tr],
  );

  const nodeById = useMemo(
    () => new Map(graph.nodes.map((node) => [node.id, node])),
    [graph.nodes],
  );

  useEffect(() => {
    setListIndex(0);
  }, [searchQuery]);

  useEffect(() => {
    if (!searchFocused) return;
    const onPointerDown = (event: MouseEvent) => {
      if (!searchBoxRef.current?.contains(event.target as Node)) {
        setSearchFocused(false);
      }
    };
    window.addEventListener("mousedown", onPointerDown);
    return () => window.removeEventListener("mousedown", onPointerDown);
  }, [searchFocused]);

  const hasQuery = searchQuery.trim().length > 0;
  const visibleHits = searchHits.slice(0, 12);
  const activePath = relationResult?.paths[activePathIndex] ?? relationResult?.paths[0] ?? null;

  return (
    <div
      className="wiki-graph__controls"
      onMouseDown={(event) => event.stopPropagation()}
      onWheel={(event) => event.stopPropagation()}
    >
      <div className="wiki-graph__toolbar">
        <div ref={searchBoxRef} className="wiki-graph__search">
          <div className="wiki-graph__search-box">
            <span className="wiki-graph__search-icon" aria-hidden>
              <IconSearch size={14} />
            </span>
            <input
              ref={searchInputRef}
              type="text"
              className="wiki-graph__search-input"
              value={searchQuery}
              placeholder={tr("wiki.graphSearchPlaceholder")}
              aria-label={tr("wiki.graphSearchPlaceholder")}
              spellCheck={false}
              onFocus={() => setSearchFocused(true)}
              onChange={(event) => {
                onSearchChange(event.target.value);
                setSearchFocused(true);
              }}
              onKeyDown={(event) => {
                if (event.key === "ArrowDown") {
                  event.preventDefault();
                  if (visibleHits.length > 0) {
                    const next = (listIndex + 1) % visibleHits.length;
                    setListIndex(next);
                  }
                } else if (event.key === "ArrowUp") {
                  event.preventDefault();
                  if (visibleHits.length > 0) {
                    const prev = (listIndex - 1 + visibleHits.length) % visibleHits.length;
                    setListIndex(prev);
                  }
                } else if (event.key === "Enter") {
                  const chosen = visibleHits[listIndex] ?? visibleHits[0];
                  if (chosen) {
                    event.preventDefault();
                    if (event.ctrlKey || event.metaKey) {
                      onOpenPage(chosen.node.path);
                    } else {
                      onSelectNode(chosen.node.id, true);
                      setSearchFocused(false);
                    }
                  }
                } else if (event.key === "Escape") {
                  event.preventDefault();
                  if (searchFocused) {
                    setSearchFocused(false);
                  } else if (hasQuery) {
                    onSearchChange("");
                  }
                }
              }}
            />
            {hasQuery ? (
              <div className="wiki-graph__search-meta">
                <span className="wiki-graph__search-count">
                  {searchHits.length > 0
                    ? `${Math.min(activeSearchIndex + 1, searchHits.length)}/${searchHits.length}`
                    : tr("wiki.graphSearchMatches", { count: 0 })}
                </span>
                {searchHits.length > 1 ? (
                  <>
                    <button
                      type="button"
                      className="wiki-graph__icon-btn"
                      aria-label={tr("wiki.graphPrev")}
                      title={tr("wiki.graphPrev")}
                      onClick={() => onSearchStep(-1)}
                    >
                      <IconChevronUp size={13} />
                    </button>
                    <button
                      type="button"
                      className="wiki-graph__icon-btn"
                      aria-label={tr("wiki.graphNext")}
                      title={tr("wiki.graphNext")}
                      onClick={() => onSearchStep(1)}
                    >
                      <IconChevronDown size={13} />
                    </button>
                  </>
                ) : null}
                <button
                  type="button"
                  className="wiki-graph__icon-btn"
                  aria-label={tr("wiki.graphSearchClear")}
                  title={tr("wiki.graphSearchClear")}
                  onClick={() => {
                    onSearchChange("");
                    setSearchFocused(false);
                  }}
                >
                  <IconClose size={13} />
                </button>
              </div>
            ) : null}
          </div>

          {searchFocused && hasQuery ? (
            <ul
              className="wiki-graph__dropdown wiki-graph__search-pop"
              role="listbox"
              aria-label={tr("wiki.graphSearchPlaceholder")}
            >
              {visibleHits.length === 0 ? (
                <li className="wiki-graph__dropdown-empty">{tr("wiki.graphSearchEmpty")}</li>
              ) : (
                visibleHits.map((hit, index) => (
                  <li key={hit.node.id} role="option" aria-selected={index === listIndex}>
                    <div
                      className={
                        "wiki-graph__search-row" + (index === listIndex ? " is-active" : "")
                      }
                      onMouseEnter={() => setListIndex(index)}
                    >
                      <button
                        type="button"
                        className="wiki-graph__search-row-main"
                        onClick={() => {
                          onSelectNode(hit.node.id, true);
                          setSearchFocused(false);
                        }}
                      >
                        <span
                          className="wiki-graph__swatch"
                          style={{ background: colors[hit.node.color] }}
                          aria-hidden
                        />
                        <span className="wiki-graph__dropdown-main">
                          <span className="wiki-graph__dropdown-title">{hit.node.label}</span>
                          <span className="wiki-graph__dropdown-sub">
                            {hit.node.id}
                            {hit.node.excerpt ? ` · ${hit.node.excerpt}` : ""}
                          </span>
                        </span>
                        <span className="wiki-graph__dropdown-deg">{hit.node.linkCount}</span>
                      </button>
                      <button
                        type="button"
                        className="wiki-graph__icon-btn"
                        aria-label={tr("wiki.graphSetStart")}
                        title={tr("wiki.graphSetStart")}
                        onClick={() => {
                          onSetRelationFrom(hit.node.id);
                          setSearchFocused(false);
                        }}
                      >
                        <IconLink size={13} />
                      </button>
                      <button
                        type="button"
                        className="wiki-graph__icon-btn"
                        aria-label={tr("wiki.graphOpenPage")}
                        title={tr("wiki.graphOpenPage")}
                        onClick={() => onOpenPage(hit.node.path)}
                      >
                        <IconExternalLink size={13} />
                      </button>
                    </div>
                  </li>
                ))
              )}
            </ul>
          ) : null}
        </div>

        <button
          type="button"
          className={
            "wiki-graph__pill" +
            (relationOpen || Boolean(relationFromId || relationToId) ? " is-active" : "")
          }
          aria-pressed={relationOpen}
          onClick={onToggleRelation}
        >
          <IconLink size={14} />
          <span>{tr("wiki.graphRelation")}</span>
        </button>

        <Select
          className="wiki-graph__layout-select"
          value={layoutMode}
          options={layoutOptions}
          placement="down"
          aria-label={tr("wiki.graphLayout")}
          title={tr("wiki.graphLayout")}
          onChange={(next) => {
            if (isWikiGraphLayoutMode(next)) onLayoutChange(next);
          }}
        />

        <div className="wiki-graph__size-control" title={tr("wiki.graphNodeSize")}>
          <span className="wiki-graph__size-dot" aria-hidden />
          <input
            type="range"
            className="wiki-graph__size-slider"
            min={0.5}
            max={2}
            step={0.1}
            value={nodeScale}
            aria-label={tr("wiki.graphNodeSize")}
            onChange={(event) => onNodeScaleChange(Number(event.target.value))}
          />
          <button
            type="button"
            className="wiki-graph__size-value"
            aria-label={tr("wiki.graphNodeSizeReset")}
            title={tr("wiki.graphNodeSizeReset")}
            onClick={() => onNodeScaleChange(1)}
          >
            {Math.round(nodeScale * 100)}%
          </button>
        </div>

        {isolatedCount > 0 ? (
          <button
            type="button"
            className={"wiki-graph__pill" + (hideIsolated ? " is-active" : "")}
            aria-pressed={hideIsolated}
            onClick={onToggleHideIsolated}
          >
            <span>{tr("wiki.graphHideIsolated")}</span>
          </button>
        ) : null}
      </div>

      {relationOpen ? (
        <section className="wiki-graph__relation-panel" aria-label={tr("wiki.graphRelation")}>
          <div className="wiki-graph__relation-inputs">
            <NodePicker
              label={tr("wiki.graphRelationFrom")}
              placeholder={tr("wiki.graphRelationPick")}
              nodes={graph.nodes}
              graph={graph}
              valueId={relationFromId}
              colors={colors}
              tr={tr}
              onSelect={onSetRelationFrom}
              onClear={() => onSetRelationFrom("")}
            />
            <button
              type="button"
              className="wiki-graph__icon-btn wiki-graph__swap-btn"
              aria-label={tr("wiki.graphRelationSwap")}
              title={tr("wiki.graphRelationSwap")}
              disabled={!relationFromId && !relationToId}
              onClick={onSwapRelation}
            >
              <IconSwitch size={14} />
            </button>
            <NodePicker
              label={tr("wiki.graphRelationTo")}
              placeholder={tr("wiki.graphRelationPick")}
              nodes={graph.nodes}
              graph={graph}
              valueId={relationToId}
              colors={colors}
              tr={tr}
              onSelect={onSetRelationTo}
              onClear={() => onSetRelationTo("")}
            />
            {relationFromId || relationToId ? (
              <button
                type="button"
                className="btn btn--sm btn--ghost wiki-graph__clear-rel"
                onClick={onClearRelation}
              >
                {tr("wiki.graphRelationClear")}
              </button>
            ) : null}
          </div>

          {relationResult ? (
            <div className="wiki-graph__relation-result">
              {relationResult.sameNode ? (
                <p className="wiki-graph__relation-msg">{tr("wiki.graphRelationSame")}</p>
              ) : relationResult.connected && activePath ? (
                <>
                  <div className="wiki-graph__relation-head">
                    <span className="wiki-graph__badge wiki-graph__badge--accent">
                      {activePath.steps.length === 1
                        ? tr("wiki.graphRelationDirect")
                        : tr("wiki.graphRelationHops", { count: activePath.steps.length })}
                    </span>
                    {relationResult.paths.length > 1 ? (
                      <div className="wiki-graph__path-tabs" role="tablist">
                        {relationResult.paths.map((path, index) => (
                          <button
                            key={path.nodeIds.join("->")}
                            type="button"
                            role="tab"
                            aria-selected={index === activePathIndex}
                            className={
                              "wiki-graph__path-tab" +
                              (index === activePathIndex ? " is-active" : "")
                            }
                            onClick={() => onSelectPathIndex(index)}
                          >
                            {tr("wiki.graphRelationPathOption", {
                              index: index + 1,
                              hops: path.steps.length,
                            })}
                          </button>
                        ))}
                      </div>
                    ) : null}
                  </div>
                  <div className="wiki-graph__chain" role="list">
                    {activePath.nodeIds.map((nodeId, idx) => {
                      const node = nodeById.get(nodeId);
                      const step = idx > 0 ? activePath.steps[idx - 1] : null;
                      if (!node) return null;
                      return (
                        <div key={`${nodeId}-${idx}`} className="wiki-graph__chain-item" role="listitem">
                          {step ? (
                            <span
                              className="wiki-graph__chain-arrow"
                              title={
                                step.direction === "mutual"
                                  ? tr("wiki.graphMutual")
                                  : step.direction === "forward"
                                    ? tr("wiki.graphOutgoing")
                                    : tr("wiki.graphIncoming")
                              }
                            >
                              {directionGlyph(step.direction)}
                            </span>
                          ) : null}
                          <button
                            type="button"
                            className="wiki-graph__node-chip"
                            onClick={() => onSelectNode(node.id, true)}
                            onDoubleClick={() => onOpenPage(node.path)}
                          >
                            <span
                              className="wiki-graph__swatch"
                              style={{ background: colors[node.color] }}
                              aria-hidden
                            />
                            <span>{node.label}</span>
                          </button>
                        </div>
                      );
                    })}
                  </div>
                </>
              ) : (
                <p className="wiki-graph__relation-msg">{tr("wiki.graphRelationNone")}</p>
              )}

              {relationResult.commonNeighbors.length > 0 ? (
                <div className="wiki-graph__relation-extra">
                  <span className="wiki-graph__relation-kicker">
                    {tr("wiki.graphRelationCommon", {
                      count: relationResult.commonNeighbors.length,
                    })}
                  </span>
                  <div className="wiki-graph__chip-row">
                    {relationResult.commonNeighbors.slice(0, 8).map((node) => (
                      <button
                        key={node.id}
                        type="button"
                        className="wiki-graph__node-chip"
                        onClick={() => onSelectNode(node.id, true)}
                      >
                        <span
                          className="wiki-graph__swatch"
                          style={{ background: colors[node.color] }}
                          aria-hidden
                        />
                        <span>{node.label}</span>
                      </button>
                    ))}
                  </div>
                </div>
              ) : null}

              {relationResult.sharedSources.length > 0 ? (
                <div className="wiki-graph__relation-extra">
                  <span className="wiki-graph__relation-kicker">
                    {tr("wiki.graphRelationSharedSources", {
                      count: relationResult.sharedSources.length,
                    })}
                  </span>
                  <div className="wiki-graph__source-list">
                    {relationResult.sharedSources.slice(0, 4).map((src) => (
                      <span key={src} className="wiki-graph__source-tag">
                        {src.replace(/^raw\//, "")}
                      </span>
                    ))}
                  </div>
                </div>
              ) : null}
            </div>
          ) : null}
        </section>
      ) : null}
    </div>
  );
}

export function WikiGraphLegendBar({
  page, pageCount, totalNodes, totalEdges, onPage,
  legend,
  hiddenFolders,
  hideIsolated,
  visibleNodeCount,
  visibleEdgeCount,
  tr,
  onToggleFolder,
  onResetFilters,
}: {
  legend: WikiGraphLegendItem[];
  page: number;
  pageCount: number;
  totalNodes: number;
  totalEdges: number;
  onPage: (page: number) => void;
  hiddenFolders: ReadonlySet<string>;
  hideIsolated: boolean;
  visibleNodeCount: number;
  visibleEdgeCount: number;
  tr: WikiGraphT;
  onToggleFolder: (folder: string) => void;
  onResetFilters: () => void;
}) {
  const hasFilters = hiddenFolders.size > 0 || hideIsolated;
  return (
    <div
      className="wiki-graph__footer"
      onMouseDown={(event) => event.stopPropagation()}
      onWheel={(event) => event.stopPropagation()}
    >
      {legend.length > 0 ? (
        <div className="wiki-graph__legend" role="group" aria-label={tr("wiki.graphLegend")}>
          {legend.map((item) => {
            const hidden = hiddenFolders.has(item.folder);
            return (
              <button
                key={item.folder || "root"}
                type="button"
                className={"wiki-graph__legend-chip" + (hidden ? " is-hidden" : "")}
                aria-pressed={!hidden}
                onClick={() => onToggleFolder(item.folder)}
              >
                <span className="wiki-graph__swatch" style={{ background: item.color }} />
                <span>{item.label}</span>
                <span className="wiki-graph__legend-count">{item.count}</span>
              </button>
            );
          })}
          {hasFilters ? (
            <button
              type="button"
              className="wiki-graph__legend-reset"
              onClick={onResetFilters}
            >
              {tr("wiki.graphFilterReset")}
            </button>
          ) : null}
        </div>
      ) : null}
      <div className="wiki-graph__status">
        {pageCount > 1 && <>
          <button className="wiki-graph__tool-btn" type="button" disabled={page === 0}
            aria-label={tr("office.prevPage")} onClick={() => onPage(page - 1)}>‹</button>
          <span>{page + 1} / {pageCount}</span>
          <button className="wiki-graph__tool-btn" type="button" disabled={page + 1 === pageCount}
            aria-label={tr("office.nextPage")} onClick={() => onPage(page + 1)}>›</button>
        </>}
        <span>
          {tr("wiki.graphStats", {
            nodes: visibleNodeCount,
            edges: visibleEdgeCount,
          })}
        </span>
        <span className="wiki-graph__status-sep" aria-hidden>
          ·
        </span>
        <span>{pageCount > 1 ? "Σ " + tr("wiki.graphStats", {nodes: totalNodes, edges: totalEdges}) : tr("wiki.graphHintDoubleClick")}</span>
      </div>
    </div>
  );
}
