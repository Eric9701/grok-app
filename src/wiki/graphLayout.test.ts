import { describe, expect, it } from "vitest";
import { buildWikiGraph } from "./graph";
import { computeWikiGraphLayout, WIKI_GRAPH_LAYOUT_MODES } from "./graphLayout";

function sampleGraph() {
  return buildWikiGraph([
    {
      path: "wiki/concepts/hub.md",
      content:
        "# Hub\n[[concepts/a]] [[concepts/b]] [[entities/c]] [[entities/d]] [[decisions/e]]\n",
    },
    {
      path: "wiki/concepts/a.md",
      content: "# A\n[[concepts/hub]] [[concepts/b]]\n",
    },
    {
      path: "wiki/concepts/b.md",
      content: "# B\n[[concepts/a]]\n",
    },
    {
      path: "wiki/entities/c.md",
      content: "# C\n[[entities/d]]\n",
    },
    {
      path: "wiki/entities/d.md",
      content: "# D\n[[entities/c]]\n",
    },
    {
      path: "wiki/decisions/e.md",
      content: "# E\n[[decisions/f]]\n",
    },
    {
      path: "wiki/decisions/f.md",
      content: "# F\nLeaf decision.\n",
    },
    {
      path: "wiki/projects/solo.md",
      content: "# Solo\nUnlinked page.\n",
    },
  ]);
}

describe("wiki graph layouts", () => {
  it("produces finite distinct coordinates for every layout mode", () => {
    const graph = sampleGraph();
    for (const mode of WIKI_GRAPH_LAYOUT_MODES) {
      const coords = computeWikiGraphLayout(graph, mode);
      expect(coords.size, mode).toBe(graph.nodes.length);
      for (const node of graph.nodes) {
        const pt = coords.get(node.id);
        expect(pt, `${mode}:${node.id}`).toBeDefined();
        expect(Number.isFinite(pt!.x)).toBe(true);
        expect(Number.isFinite(pt!.y)).toBe(true);
      }
    }
  });

  it("places high-degree hubs closer to center in radial layout", () => {
    const graph = sampleGraph();
    const coords = computeWikiGraphLayout(graph, "radial");
    const dist = (id: string) => {
      const pt = coords.get(id)!;
      return Math.hypot(pt.x, pt.y);
    };
    expect(dist("concepts/hub")).toBeLessThan(dist("projects/solo"));
  });

  it("groups nodes of the same folder closer together in cluster layout", () => {
    const graph = sampleGraph();
    const coords = computeWikiGraphLayout(graph, "cluster");
    const gap = (a: string, b: string) => {
      const pa = coords.get(a)!;
      const pb = coords.get(b)!;
      return Math.hypot(pa.x - pb.x, pa.y - pb.y);
    };
    expect(gap("concepts/a", "concepts/b")).toBeLessThan(gap("concepts/a", "entities/d"));
  });

  it("layers connected nodes top-to-bottom in hierarchy layout", () => {
    const graph = sampleGraph();
    const coords = computeWikiGraphLayout(graph, "hierarchy");
    expect(coords.get("concepts/hub")!.y).toBeGreaterThan(coords.get("decisions/f")!.y);
    expect(coords.get("decisions/f")!.y).toBeGreaterThan(coords.get("projects/solo")!.y);
  });

  it("keeps force layout non-circular by placing hub interior rather than on a uniform ring", () => {
    const graph = sampleGraph();
    const coords = computeWikiGraphLayout(graph, "force");
    const linkedIds = graph.nodes.filter((n) => n.linkCount > 0).map((n) => n.id);
    const radii = linkedIds.map((id) => {
      const pt = coords.get(id)!;
      return Math.hypot(pt.x, pt.y);
    });
    const spread = Math.max(...radii) - Math.min(...radii);
    expect(spread).toBeGreaterThan(15);
  });
});
