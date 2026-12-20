/** @vitest-environment jsdom */
import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createT } from "@/i18n";

const { mockCamera, mockHandlers, mockReadPages, mockGraphPages, mockGraphMatches } = vi.hoisted(() => ({
  mockGraphPages: vi.fn(),
  mockGraphMatches: vi.fn(),
  mockCamera: {
    ratio: 1,
    animate: vi.fn(async () => undefined),
    zoomIn: vi.fn(async () => undefined),
    zoomOut: vi.fn(async () => undefined),
    reset: vi.fn(async () => undefined),
  },
  mockHandlers: new Map<string, Array<(payload: Record<string, unknown>) => void>>(),
  mockReadPages: vi.fn(),
}));

vi.mock("@/lib/api/wiki", () => ({
  wikiGraphPages: mockGraphPages,
  wikiGraphMatches: mockGraphMatches,
  wikiReadPages: (...args: unknown[]) => mockReadPages(...args),
}));

vi.mock("sigma", () => {
  class MockSigma {
    private graph: {
      getNodeAttributes: (id: string) => { x: number; y: number };
    };
    constructor(graph: { getNodeAttributes: (id: string) => { x: number; y: number } }) {
      this.graph = graph;
    }
    on(event: string, handler: (payload: Record<string, unknown>) => void) {
      const list = mockHandlers.get(event) ?? [];
      list.push(handler);
      mockHandlers.set(event, list);
      return this;
    }
    getCamera() {
      return mockCamera;
    }
    getNodeDisplayData(nodeId: string) {
      try {
        const attrs = this.graph.getNodeAttributes(nodeId);
        return { x: attrs.x ?? 0.5, y: attrs.y ?? 0.5 };
      } catch {
        return undefined;
      }
    }
    refresh() {
      return this;
    }
    kill() {}
  }
  return { default: MockSigma };
});

import { WikiGraph } from "./WikiGraph";

const SAMPLE_PAGES = [
  {
    path: "wiki/concepts/pump.md",
    content:
      "---\ntitle: 水泵\ntype: concept\nsources: [raw/manual.md]\n---\n\n# 水泵\n核心动力部件，连接 [[concepts/valve]]。\n",
  },
  {
    path: "wiki/concepts/valve.md",
    content:
      "---\ntitle: 阀门\ntype: concept\n---\n\n# 阀门\n控制流量，连接 [[concepts/pump]] 与 [[entities/pipe]]。\n",
  },
  {
    path: "wiki/entities/pipe.md",
    content:
      "---\ntitle: 管道\ntype: entity\nsources: [raw/manual.md]\n---\n\n# 管道\n输送液体介质。\n",
  },
  {
    path: "wiki/decisions/solo.md",
    content: "---\ntitle: 选型记录\ntype: decision\n---\n\n# 选型记录\n尚未关联的孤立页面。\n",
  },
];

describe("WikiGraph interactions", () => {
  const tr = createT("zh");

  beforeEach(() => {
    mockHandlers.clear();
    mockCamera.animate.mockClear();
    mockCamera.zoomIn.mockClear();
    mockCamera.zoomOut.mockClear();
    mockCamera.reset.mockClear();
    mockReadPages.mockClear().mockResolvedValue(SAMPLE_PAGES);
    mockGraphPages.mockRejectedValue(new Error("offline"));
    mockGraphMatches.mockResolvedValue([]);
  });

  it("finds indexed body text outside the excerpt without fetching Markdown", async () => {
    const path = "wiki/concepts/late.md";
    mockGraphPages.mockResolvedValue([{
      path, title: "设备", pageType: "concept", excerpt: "摘要", links: [], sources: [],
    }]);
    mockGraphMatches.mockResolvedValue([path]);
    render(<WikiGraph projectPath="E:/indexed" pages={[path]} tr={tr} onOpen={vi.fn()} />);
    const input = await screen.findByPlaceholderText(tr("wiki.graphSearchPlaceholder"));
    fireEvent.change(input, {target: {value:"专用水泵"}});
    expect(await screen.findByText("1/1")).toBeInTheDocument();
    fireEvent.keyDown(input, {key:"Enter"});
    expect(await screen.findByRole("heading", {name:"设备"})).toBeInTheDocument();
    expect(mockReadPages).not.toHaveBeenCalled();
  });

  it("loads every fallback batch, pages through the overview and selects an offscreen hit", async () => {
    const pages = Array.from({length: 1201}, (_,i) => "wiki/concepts/node" + i + ".md");
    mockReadPages.mockImplementation(async (_,paths: string[]) =>
      paths.map(path => ({path, content: "# " + path.slice(14,-3)})));
    render(<WikiGraph projectPath="E:/large" pages={pages} tr={tr} onOpen={vi.fn()} />);
    const next = await screen.findByRole("button", {name: tr("office.nextPage")});
    expect(screen.getByText("1 / 3")).toBeInTheDocument();
    fireEvent.click(next);
    expect(screen.getByText("2 / 3")).toBeInTheDocument();
    const input = screen.getByPlaceholderText(tr("wiki.graphSearchPlaceholder"));
    fireEvent.change(input, {target: {value:"node1200"}});
    fireEvent.keyDown(input, {key:"Enter"});
    expect(await screen.findByRole("heading", {name:"node1200"})).toBeInTheDocument();
  });

  afterEach(() => {
    cleanup();
  });

  it("supports quick search, keyboard focus, node inspector, and opening page", async () => {
    const onOpen = vi.fn();
    render(
      <WikiGraph
        projectPath="E:/notes"
        pages={SAMPLE_PAGES.map((p) => p.path)}
        tr={tr}
        onOpen={onOpen}
      />,
    );

    const searchInput = await screen.findByPlaceholderText("按标题、路径或正文搜索节点…");
    fireEvent.focus(searchInput);
    fireEvent.change(searchInput, { target: { value: "管道" } });

    expect(await screen.findByText("1/1")).toBeInTheDocument();
    fireEvent.keyDown(searchInput, { key: "Enter" });

    // Selecting from search opens the node inspector and animates the camera.
    expect(await screen.findByRole("heading", { name: "管道" })).toBeInTheDocument();
    expect(mockCamera.animate).toHaveBeenCalled();

    // Shared source suggestion ("水泵") appears in the inspector.
    expect(screen.getByText("共同来源")).toBeInTheDocument();

    // Clicking "打开页面" triggers onOpen with the page path.
    fireEvent.click(screen.getByRole("button", { name: "打开页面" }));
    expect(onOpen).toHaveBeenCalledWith("wiki/entities/pipe.md");
  });

  it("finds multi-hop relations between two nodes and displays path chain", async () => {
    render(
      <WikiGraph
        projectPath="E:/notes"
        pages={SAMPLE_PAGES.map((p) => p.path)}
        tr={tr}
        onOpen={vi.fn()}
      />,
    );

    const relationBtn = await screen.findByRole("button", { name: "关系查找" });
    fireEvent.click(relationBtn);

    const fromInput = screen.getByLabelText("起点节点");
    const toInput = screen.getByLabelText("目标节点");

    fireEvent.focus(fromInput);
    fireEvent.change(fromInput, { target: { value: "水泵" } });
    fireEvent.keyDown(fromInput, { key: "Enter" });

    fireEvent.focus(toInput);
    fireEvent.change(toInput, { target: { value: "管道" } });
    fireEvent.keyDown(toInput, { key: "Enter" });

    // Shortest path is 水泵 <-> 阀门 -> 管道 (2 hops)
    expect(await screen.findByText("2 步关联")).toBeInTheDocument();
    expect(screen.getByText("共同关联（1）")).toBeInTheDocument();
    expect(screen.getByText("共同来源（1）")).toBeInTheDocument();
  });

  it("toggles isolated nodes and category filters in legend bar", async () => {
    render(
      <WikiGraph
        projectPath="E:/notes"
        pages={SAMPLE_PAGES.map((p) => p.path)}
        tr={tr}
        onOpen={vi.fn()}
      />,
    );

    expect(await screen.findByText("4 个节点 · 2 条连线")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "隐藏孤立节点" }));
    expect(await screen.findByText("3 个节点 · 2 条连线")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "全部显示" }));
    expect(await screen.findByText("4 个节点 · 2 条连线")).toBeInTheDocument();
  });

  it("opens page directly on doubleClickNode event", async () => {
    const onOpen = vi.fn();
    render(
      <WikiGraph
        projectPath="E:/notes"
        pages={SAMPLE_PAGES.map((p) => p.path)}
        tr={tr}
        onOpen={onOpen}
      />,
    );

    await screen.findByPlaceholderText("按标题、路径或正文搜索节点…");

    const dblClick = mockHandlers.get("doubleClickNode")?.[0];
    expect(dblClick).toBeTypeOf("function");
    const preventSigmaDefault = vi.fn();
    dblClick!({ node: "concepts/pump", preventSigmaDefault });

    await waitFor(() => {
      expect(preventSigmaDefault).toHaveBeenCalled();
      expect(onOpen).toHaveBeenCalledWith("wiki/concepts/pump.md");
    });
  });

  it("switches between graph layouts and persists the selected layout", async () => {
    window.localStorage.removeItem("atlas.wikiGraph.layout");
    render(
      <WikiGraph
        projectPath="E:/notes"
        pages={SAMPLE_PAGES.map((p) => p.path)}
        tr={tr}
        onOpen={vi.fn()}
      />,
    );

    const layoutBtn = await screen.findByRole("button", { name: "布局" });
    expect(layoutBtn).toHaveTextContent("力导向聚类");

    fireEvent.click(layoutBtn);
    const radialOption = await screen.findByRole("button", { name: "核心辐射" });
    fireEvent.click(radialOption);

    await waitFor(() => {
      expect(layoutBtn).toHaveTextContent("核心辐射");
      expect(window.localStorage.getItem("atlas.wikiGraph.layout")).toBe("radial");
      expect(mockCamera.reset).toHaveBeenCalled();
    });
  });

  it("adjusts and resets node size via the toolbar slider", async () => {
    window.localStorage.removeItem("atlas.wikiGraph.nodeScale");
    render(
      <WikiGraph
        projectPath="E:/notes"
        pages={SAMPLE_PAGES.map((p) => p.path)}
        tr={tr}
        onOpen={vi.fn()}
      />,
    );

    const slider = await screen.findByRole("slider", { name: "节点大小" });
    expect(slider).toHaveValue("1");

    fireEvent.change(slider, { target: { value: "0.7" } });
    expect(slider).toHaveValue("0.7");
    expect(screen.getByRole("button", { name: "重置节点大小" })).toHaveTextContent("70%");
    expect(window.localStorage.getItem("atlas.wikiGraph.nodeScale")).toBe("0.7");

    fireEvent.click(screen.getByRole("button", { name: "重置节点大小" }));
    expect(slider).toHaveValue("1");
    expect(window.localStorage.getItem("atlas.wikiGraph.nodeScale")).toBe("1");
  });
});
