import { describe, expect, it } from "vitest";
import { graphWindow, overview, PAGE_SIZE } from "./graphWindow";
import {
  buildWikiGraph,
  collectNeighborhood,
  findWikiGraphRelations,
  searchWikiGraph,
} from "./graph";

function page(path: string, content: string) {
  return { path, content };
}

describe("wiki graph", () => {
  it.each([400,401,1000,5000,10000,50000])("makes all %i nodes reachable in bounded views", count => {
    const graph = buildWikiGraph(Array.from({length:count},(_,i) => ({
      path: "wiki/concepts/n"+i+".md", content: "[[n"+((i+1)%count)+"]]",
    })));
    const ordered = overview(graph.nodes);
    expect(graph.edges).toHaveLength(count);
    const visited = new Set<string>();
    for (let i=0; i<Math.ceil(count/PAGE_SIZE); i++) {
      const view = graphWindow(graph,ordered,i,new Set(["concepts/n0"]));
      expect(view.nodes.length).toBeLessThanOrEqual(PAGE_SIZE+1);
      view.nodes.forEach(n => visited.add(n.id));
    }
    expect(visited.size).toBe(count);
  }, 20000);
  it("links a relative path and a unique short name", () => {
    const graph = buildWikiGraph([
      page(
        "wiki/concepts/pump.md",
        ["---", "title: 水泵", "type: concept", "---", "", "See [[concepts/valve]] and [[pipe]]."].join("\n"),
      ),
      page("wiki/concepts/valve.md", "# 阀门\n"),
      page("wiki/entities/pipe.md", "# 管道\n"),
    ]);
    expect(graph.nodes.map((node) => node.id)).toEqual([
      "concepts/pump",
      "concepts/valve",
      "entities/pipe",
    ]);
    expect(graph.edges).toEqual([
      expect.objectContaining({
        source: "concepts/pump",
        target: "concepts/valve",
        direction: "forward",
      }),
      expect.objectContaining({
        source: "concepts/pump",
        target: "entities/pipe",
        direction: "forward",
      }),
    ]);
  });

  it("does not connect a short name that belongs to two pages", () => {
    const graph = buildWikiGraph([
      page("wiki/concepts/pump.md", "[[pump]]\n"),
      page("wiki/entities/pump.md", "# Pump\n"),
    ]);
    expect(graph.edges).toEqual([]);
  });

  it("drops aggregate pages, query pages, and links that point at them", () => {
    const graph = buildWikiGraph([
      page("wiki/index.md", "[[concepts/pump]]\n"),
      page("wiki/overview.md", "[[concepts/pump]]\n"),
      page("wiki/log.md", "[[concepts/pump]]\n"),
      page("wiki/queries/saved.md", "---\ntype: query\n---\n\n[[concepts/pump]]\n"),
      page("wiki/concepts/pump.md", "See [[index]] and [[queries/saved]].\n"),
    ]);
    expect(graph.nodes.map((node) => node.id)).toEqual(["concepts/pump"]);
    expect(graph.edges).toEqual([]);
  });

  it("keeps one undirected edge marked mutual when both pages link each other", () => {
    const graph = buildWikiGraph([
      page("wiki/concepts/pump.md", "[[concepts/valve]]\n"),
      page("wiki/concepts/valve.md", "[[concepts/pump]]\n"),
    ]);
    expect(graph.edges).toHaveLength(1);
    expect(graph.edges[0]?.weight).toBeGreaterThan(3);
    expect(graph.edges[0]?.direction).toBe("mutual");
  });

  it("does not connect pages that only share a source", () => {
    const graph = buildWikiGraph([
      page(
        "wiki/concepts/pump.md",
        "---\ntype: concept\nsources: [raw/sources/note.md]\nrelated: [\"[[concepts/valve]]\"]\n---\n\n# 水泵\n",
      ),
      page(
        "wiki/concepts/valve.md",
        "---\ntype: concept\nsources: [raw/sources/note.md]\n---\n\n# 阀门\n",
      ),
      page(
        "wiki/concepts/pipe.md",
        "---\ntype: concept\nsources: [raw/sources/note.md]\n---\n\n# 管道\n",
      ),
    ]);
    expect(graph.edges.map((edge) => [edge.source, edge.target])).toEqual([
      ["concepts/pump", "concepts/valve"],
    ]);
    const linked = buildWikiGraph([
      page("wiki/concepts/pump.md", "---\ntype: concept\n---\n\n[[concepts/valve]]\n"),
      page("wiki/concepts/valve.md", "---\ntype: concept\n---\n\n# 阀门\n"),
    ]);
    expect(graph.edges[0]?.weight).toBeGreaterThan(linked.edges[0]?.weight ?? 0);
  });

  it("paints each folder with a different color", () => {
    const graph = buildWikiGraph([
      page("wiki/concepts/a.md", "---\ntype: concept\n---\n"),
      page("wiki/decisions/b.md", "---\ntype: decision\n---\n"),
      page("wiki/entities/c.md", "---\ntype: entity\n---\n"),
      page("wiki/projects/d.md", "---\ntype: project\n---\n"),
      page("wiki/note.md", "---\ntype: note\n---\n"),
    ]);
    const colors = graph.nodes.map((node) => node.color);
    expect(new Set(colors).size).toBe(5);
    expect(colors).toEqual(["accent", "warning", "success", "muted", "danger"]);
  });

  it("searches nodes by title, path, and body excerpt with filters", () => {
    const graph = buildWikiGraph([
      page(
        "wiki/concepts/cache.md",
        "---\ntitle: 分布式缓存\ntype: concept\n---\n\n# 分布式缓存\n用于降低数据库读取延迟，配合 [[entities/redis]] 使用。\n",
      ),
      page(
        "wiki/entities/redis.md",
        "---\ntitle: Redis\ntype: entity\n---\n\n# Redis\n内存键值存储，常做缓存层。\n",
      ),
      page(
        "wiki/decisions/isolated.md",
        "---\ntitle: 缓存淘汰策略\ntype: decision\n---\n\n采用 LRU 策略。\n",
      ),
    ]);

    const hits = searchWikiGraph(graph, "缓存");
    expect(hits.map((hit) => hit.node.id)).toEqual([
      "decisions/isolated",
      "concepts/cache",
      "entities/redis",
    ]);
    expect(hits[2]?.matchField).toBe("content");

    const filtered = searchWikiGraph(graph, "缓存", {
      hideIsolated: true,
      hiddenFolders: new Set(["entities"]),
    });
    expect(filtered.map((hit) => hit.node.id)).toEqual(["concepts/cache"]);

    const multiToken = searchWikiGraph(graph, "redis 缓存");
    expect(multiToken.map((hit) => hit.node.id)).toEqual(["concepts/cache", "entities/redis"]);
  });

  it("collects 1-hop and 2-hop neighborhoods plus shared-source suggestions", () => {
    const graph = buildWikiGraph([
      page(
        "wiki/concepts/a.md",
        "---\ntitle: A\nsources: [raw/doc.md]\n---\n\n[[concepts/b]] [[concepts/c]]\n",
      ),
      page(
        "wiki/concepts/b.md",
        "---\ntitle: B\n---\n\n[[concepts/a]] [[concepts/d]]\n",
      ),
      page("wiki/concepts/c.md", "---\ntitle: C\n---\n\nOnly linked from A.\n"),
      page("wiki/concepts/d.md", "---\ntitle: D\n---\n\nTwo hops from A.\n"),
      page(
        "wiki/entities/e.md",
        "---\ntitle: E\nsources: [raw/doc.md]\n---\n\nShares source with A.\n",
      ),
      page("wiki/concepts/f.md", "---\ntitle: F\n---\n\n[[concepts/a]]\n"),
    ]);

    const hop1 = collectNeighborhood(graph, "concepts/a", 1);
    expect(hop1).not.toBeNull();
    expect(hop1!.mutual.map((n) => n.id)).toEqual(["concepts/b"]);
    expect(hop1!.outgoing.map((n) => n.id)).toEqual(["concepts/c"]);
    expect(hop1!.incoming.map((n) => n.id)).toEqual(["concepts/f"]);
    expect(hop1!.secondHop).toEqual([]);
    expect(hop1!.sharedSourceNodes.map((item) => item.node.id)).toEqual(["entities/e"]);

    const hop2 = collectNeighborhood(graph, "concepts/a", 2);
    expect(hop2!.secondHop.map((n) => n.id)).toEqual(["concepts/d"]);
    expect(hop2!.distances.get("concepts/d")).toBe(2);
  });

  it("finds shortest relation paths, step directions, common neighbors, and disconnected state", () => {
    const graph = buildWikiGraph([
      page(
        "wiki/concepts/alpha.md",
        "---\ntitle: Alpha\nsources: [raw/paper.md]\n---\n\nLinks to [[concepts/beta]] and [[concepts/gamma]].\n",
      ),
      page(
        "wiki/concepts/beta.md",
        "---\ntitle: Beta\n---\n\nLinks back to [[concepts/alpha]].\n",
      ),
      page(
        "wiki/concepts/gamma.md",
        "---\ntitle: Gamma\n---\n\nPoints to [[concepts/delta]].\n",
      ),
      page(
        "wiki/concepts/delta.md",
        "---\ntitle: Delta\nsources: [raw/paper.md]\n---\n\nPoints to [[concepts/beta]].\n",
      ),
      page("wiki/concepts/island.md", "---\ntitle: Island\n---\n\nDisconnected.\n"),
    ]);

    const result = findWikiGraphRelations(graph, "concepts/alpha", "concepts/delta");
    expect(result).not.toBeNull();
    expect(result!.connected).toBe(true);
    expect(result!.directEdge).toBeNull();
    expect(result!.paths.length).toBeGreaterThanOrEqual(2);
    expect(result!.paths[0]?.steps).toHaveLength(2);
    expect(result!.commonNeighbors.map((n) => n.id).sort()).toEqual([
      "concepts/beta",
      "concepts/gamma",
    ]);
    expect(result!.sharedSources).toEqual(["raw/paper.md"]);

    // Verify step direction along path alpha -> beta <- delta
    const viaBeta = result!.paths.find((path) => path.nodeIds[1] === "concepts/beta");
    expect(viaBeta?.steps[0]?.direction).toBe("mutual");
    expect(viaBeta?.steps[1]?.direction).toBe("backward");

    const disconnected = findWikiGraphRelations(graph, "concepts/alpha", "concepts/island");
    expect(disconnected?.connected).toBe(false);
    expect(disconnected?.paths).toEqual([]);

    const same = findWikiGraphRelations(graph, "concepts/alpha", "concepts/alpha");
    expect(same?.sameNode).toBe(true);
  });
});

it("keeps cross-batch edges and resolves a case-insensitive link beyond page 400", () => {
  const pages = Array.from({ length: 401 }, (_, i) => ({
    path: `wiki/concepts/p${i}.md`,
    content: i === 0 ? "[[P400]]" : i === 400 ? "[[concepts/p1]]" : "",
  }));
  const graph = buildWikiGraph(pages);
  expect(graph.nodes).toHaveLength(401);
  expect(findWikiGraphRelations(graph, "concepts/p0", "concepts/p1")?.paths[0]?.nodeIds)
    .toEqual(["concepts/p0", "concepts/p400", "concepts/p1"]);
});
