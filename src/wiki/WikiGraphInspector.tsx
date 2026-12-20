import { useState } from "react";
import { IconClose, IconExternalLink, IconLink, IconTarget } from "@/components/icons";
import type {
  WikiGraphColor,
  WikiGraphNeighborhood,
  WikiGraphNode,
} from "./graph";
import { wikiGraphFolderLabel, type WikiGraphT } from "./WikiGraphControls";

function RelationGroup({
  tr,
  title,
  glyph,
  nodes,
  colors,
  onSelect,
  onHover,
}: {
  title: string;
  tr: WikiGraphT;
  glyph: string;
  nodes: WikiGraphNode[];
  colors: Record<WikiGraphColor, string>;
  onSelect: (id: string) => void;
  onHover: (id: string | null) => void;
}) {
  const [offset, setOffset] = useState(0);
  const start = offset < nodes.length ? offset : 0;
  if (nodes.length === 0) return null;
  return (
    <section className="wiki-graph__rel-group">
      <h4 className="wiki-graph__rel-title">
        <span>{title}</span>
        <span className="wiki-graph__rel-count">{nodes.length}</span>
      </h4>
      <ul className="wiki-graph__rel-list">
        {nodes.slice(start, start + 50).map((node) => (
          <li key={node.id}>
            <button
              type="button"
              className="wiki-graph__rel-item"
              onClick={() => onSelect(node.id)}
              onMouseEnter={() => onHover(node.id)}
              onMouseLeave={() => onHover(null)}
            >
              <span className="wiki-graph__rel-glyph" aria-hidden>
                {glyph}
              </span>
              <span
                className="wiki-graph__swatch"
                style={{ background: colors[node.color] }}
                aria-hidden
              />
              <span className="wiki-graph__rel-label">{node.label}</span>
              <span className="wiki-graph__rel-deg">{node.linkCount}</span>
            </button>
          </li>
        ))}
      </ul>
      {nodes.length > 50 && (
        <div className="wiki-graph__rel-title">
          <button type="button" className="wiki-graph__tool-btn" disabled={!start}
            onClick={() => setOffset(start - 50)}>{tr("office.prevPage")}</button>
          {start + 1}–{Math.min(nodes.length, start + 50)}
          <button type="button" className="wiki-graph__tool-btn" disabled={start + 50 >= nodes.length}
            onClick={() => setOffset(start + 50)}>{tr("office.nextPage")}</button>
        </div>
      )}
    </section>
  );
}

export function WikiGraphInspector({
  neighborhood,
  hopDepth,
  relationFromId,
  colors,
  tr,
  onChangeHopDepth,
  onSelectNode,
  onHoverNode,
  onFocusNode,
  onOpenPage,
  onSetAsStart,
  onSetAsTarget,
  onClose,
}: {
  neighborhood: WikiGraphNeighborhood;
  hopDepth: 1 | 2;
  relationFromId: string;
  colors: Record<WikiGraphColor, string>;
  tr: WikiGraphT;
  onChangeHopDepth: (depth: 1 | 2) => void;
  onSelectNode: (id: string) => void;
  onHoverNode: (id: string | null) => void;
  onFocusNode: (id: string) => void;
  onOpenPage: (path: string) => void;
  onSetAsStart: (id: string) => void;
  onSetAsTarget: (id: string) => void;
  onClose: () => void;
}) {
  const { focus, mutual, outgoing, incoming, secondHop, sharedSourceNodes } = neighborhood;
  const hasDirect = mutual.length > 0 || outgoing.length > 0 || incoming.length > 0;
  const canSetAsTarget = Boolean(relationFromId && relationFromId !== focus.id);

  return (
    <aside
      className="wiki-graph__inspector"
      aria-label={focus.label}
      onMouseDown={(event) => event.stopPropagation()}
      onWheel={(event) => event.stopPropagation()}
    >
      <header className="wiki-graph__inspector-head">
        <div className="wiki-graph__inspector-title-wrap">
          <span className="wiki-graph__inspector-kind">
            <span
              className="wiki-graph__swatch"
              style={{ background: colors[focus.color] }}
              aria-hidden
            />
            <span>{wikiGraphFolderLabel(focus.folder, tr)}</span>
          </span>
          <h3 className="wiki-graph__inspector-title">{focus.label}</h3>
          <p className="wiki-graph__inspector-path">{focus.id}</p>
        </div>
        <button
          type="button"
          className="wiki-graph__icon-btn"
          aria-label={tr("common.close")}
          onClick={onClose}
        >
          <IconClose size={15} />
        </button>
      </header>

      {focus.excerpt ? <p className="wiki-graph__inspector-excerpt">{focus.excerpt}</p> : null}

      <div className="wiki-graph__inspector-actions">
        <button
          type="button"
          className="btn btn--sm btn--primary"
          onClick={() => onOpenPage(focus.path)}
        >
          <IconExternalLink size={13} />
          <span>{tr("wiki.graphOpenPage")}</span>
        </button>
        <button
          type="button"
          className="btn btn--sm btn--ghost"
          onClick={() => onFocusNode(focus.id)}
        >
          <IconTarget size={13} />
          <span>{tr("wiki.graphFocus")}</span>
        </button>
        {canSetAsTarget ? (
          <button
            type="button"
            className="btn btn--sm btn--ghost"
            onClick={() => onSetAsTarget(focus.id)}
          >
            <IconLink size={13} />
            <span>{tr("wiki.graphSetTarget")}</span>
          </button>
        ) : (
          <button
            type="button"
            className="btn btn--sm btn--ghost"
            onClick={() => onSetAsStart(focus.id)}
          >
            <IconLink size={13} />
            <span>{tr("wiki.graphSetStart")}</span>
          </button>
        )}
      </div>

      <div className="wiki-graph__hop-bar" role="group">
        <button
          type="button"
          className={"wiki-graph__hop-btn" + (hopDepth === 1 ? " is-active" : "")}
          aria-pressed={hopDepth === 1}
          onClick={() => onChangeHopDepth(1)}
        >
          {tr("wiki.graphHops1")}
        </button>
        <button
          type="button"
          className={"wiki-graph__hop-btn" + (hopDepth === 2 ? " is-active" : "")}
          aria-pressed={hopDepth === 2}
          onClick={() => onChangeHopDepth(2)}
        >
          {tr("wiki.graphHops2")}
        </button>
      </div>

      <div key={focus.id} className="wiki-graph__inspector-body">
        {!hasDirect && sharedSourceNodes.length === 0 ? (
          <p className="wiki-graph__inspector-empty">{tr("wiki.graphNoLinks")}</p>
        ) : null}

        <RelationGroup
          tr={tr}
          title={tr("wiki.graphMutual")}
          glyph="↔"
          nodes={mutual}
          colors={colors}
          onSelect={onSelectNode}
          onHover={onHoverNode}
        />
        <RelationGroup
          tr={tr}
          title={tr("wiki.graphOutgoing")}
          glyph="→"
          nodes={outgoing}
          colors={colors}
          onSelect={onSelectNode}
          onHover={onHoverNode}
        />
        <RelationGroup
          tr={tr}
          title={tr("wiki.graphIncoming")}
          glyph="←"
          nodes={incoming}
          colors={colors}
          onSelect={onSelectNode}
          onHover={onHoverNode}
        />
        {hopDepth === 2 ? (
          <RelationGroup
            tr={tr}
            title={tr("wiki.graphSecondHop")}
            glyph="··"
            nodes={secondHop}
            colors={colors}
            onSelect={onSelectNode}
            onHover={onHoverNode}
          />
        ) : null}

        {sharedSourceNodes.length > 0 ? (
          <section className="wiki-graph__rel-group">
            <h4 className="wiki-graph__rel-title">
              <span>{tr("wiki.graphSharedSources")}</span>
              <span className="wiki-graph__rel-count">{sharedSourceNodes.length}</span>
            </h4>
            <ul className="wiki-graph__rel-list">
              {sharedSourceNodes.map(({ node, sharedCount }) => (
                <li key={node.id}>
                  <button
                    type="button"
                    className="wiki-graph__rel-item"
                    onClick={() => onSelectNode(node.id)}
                    onMouseEnter={() => onHoverNode(node.id)}
                    onMouseLeave={() => onHoverNode(null)}
                  >
                    <span
                      className="wiki-graph__swatch"
                      style={{ background: colors[node.color] }}
                      aria-hidden
                    />
                    <span className="wiki-graph__rel-label">{node.label}</span>
                    <span className="wiki-graph__rel-deg">×{sharedCount}</span>
                  </button>
                </li>
              ))}
            </ul>
          </section>
        ) : null}
      </div>
    </aside>
  );
}
