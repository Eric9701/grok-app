#!/usr/bin/env node
/**
 * Issue-board MCP. The host owns the ledger; this process only forwards tools
 * to the loopback API. The token stays in the endpoint file, never in argv.
 *
 * GROK_APP_ISSUE_BOARD_ENDPOINT  path to session-api.json ({url, token})
 * ISSUE_BOARD_ACTOR              comment / create actor, default "external"
 */

import { readFileSync, writeSync } from "node:fs";
import { createInterface } from "node:readline";

const ENDPOINT_ENV = "GROK_APP_ISSUE_BOARD_ENDPOINT";
const ACTOR_ENV = "ISSUE_BOARD_ACTOR";

function env(name) {
  return String(process.env[name] ?? "").trim();
}

function actor() {
  return env(ACTOR_ENV) || "external";
}

function endpoint() {
  const file = env(ENDPOINT_ENV);
  if (!file) {
    throw new Error(`${ENDPOINT_ENV} is not set: AtlasBuddy is not reachable`);
  }
  let raw;
  try {
    raw = JSON.parse(readFileSync(file, "utf8"));
  } catch (e) {
    throw new Error(`cannot read the host endpoint file (${file}): ${e.message}`);
  }
  const url = String(raw?.url ?? "").trim().replace(/\/+$/, "");
  const token = String(raw?.token ?? "").trim();
  if (!url || !token) {
    throw new Error(`host endpoint file (${file}) has no url/token`);
  }
  return { url, token };
}

async function call(method, path, body) {
  const { url, token } = endpoint();
  const res = await fetch(`${url}${path}`, {
    method,
    headers: {
      "content-type": "application/json",
      "x-grok-token": token,
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  let json = null;
  try {
    json = text ? JSON.parse(text) : null;
  } catch {
    json = null;
  }
  if (!res.ok) {
    const message =
      (json && (json.message || json.error)) ||
      (text.trim() ? text.trim() : `HTTP ${res.status}`);
    throw new Error(String(message));
  }
  return json;
}

const TOOLS = [
  {
    name: "issue_projects",
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
    description: "List task projects. A project is a shared goal and working directory, separate from a sidebar folder.",
    inputSchema: { type: "object", properties: {} },
  },
  {
    name: "issue_agents",
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
    description:
      "List assignees. Use the id, not the display name. The id \"human\" records a person and never starts a run.",
    inputSchema: { type: "object", properties: {} },
  },
  {
    name: "issue_list",
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
    description: "List issues. Filter by project_id, status, assignee_id, or category_id. Pass unscoped true for issues with no project.",
    inputSchema: {
      type: "object",
      properties: {
        project_id: { type: "string" },
        unscoped: { type: "boolean" },
        status: {
          type: "string",
          description: "backlog, todo, in_progress, in_review, blocked, done, or cancelled",
        },
        assignee_id: { type: "string" },
        category_id: {
          type: "string",
          description: "Preset ids: requirement, design, development, bugfix, other. Or a custom category id.",
        },
      },
    },
  },
  {
    name: "issue_get",
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
    description: "Read one issue by id or key such as T-12, including comments and recent runs.",
    inputSchema: {
      type: "object",
      properties: { id: { type: "string" } },
      required: ["id"],
    },
  },
  {
    name: "issue_create",
    annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
    description:
      "Create an issue. The same open title in the same project returns the existing issue unless allow_duplicate is true. A repeated client_token returns the same issue and does not queue another run. Assigning an agent (not human) with start true (the default) queues a run when status is not backlog, done, or cancelled. A finished run does not mark the issue done.",
    inputSchema: {
      type: "object",
      properties: {
        project_id: { type: "string" },
        title: { type: "string" },
        description: { type: "string" },
        status: { type: "string" },
        priority: { type: "string", description: "none, low, medium, high, or urgent" },
        category_id: {
          type: "string",
          description: "Category id. Omitted issues use other. Does not change how a run is queued.",
        },
        assignee_id: { type: "string" },
        start: {
          type: "boolean",
          description: "Default true. False records the assignee without queueing a run.",
        },
        client_token: { type: "string" },
        allow_duplicate: { type: "boolean" },
      },
      required: ["title"],
    },
  },
  {
    name: "issue_comment",
    annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
    description: "Append a comment. This does not by itself start a run.",
    inputSchema: {
      type: "object",
      properties: {
        id: { type: "string", description: "Issue id or T-key" },
        body: { type: "string" },
      },
      required: ["id", "body"],
    },
  },
  {
    name: "issue_assign",
    annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
    description:
      "Set or clear the assignee. start defaults to true and queues a run for an agent when the issue is not backlog, done, or cancelled and no run is already active. Pass start false to record ownership only. human never starts a run. This does not stop a run that is already underway.",
    inputSchema: {
      type: "object",
      properties: {
        id: { type: "string" },
        assignee_id: { type: "string", description: "Agent id, \"human\", or empty to unassign" },
        start: { type: "boolean" },
      },
      required: ["id"],
    },
  },
  {
    name: "issue_project",
    annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
    description:
      "Move an issue to another project, or clear the project when project_id is empty. The issue key stays the same. This does not queue a run, and a run already underway keeps the working directory it claimed. An open issue cannot move onto a project that already has an open issue with the same title.",
    inputSchema: {
      type: "object",
      properties: {
        id: { type: "string", description: "Issue id or T-key" },
        project_id: { type: "string", description: "Destination project id, or empty to clear" },
      },
      required: ["id"],
    },
  },
  {
    name: "issue_categories",
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
    description:
      "List task categories. Preset ids are requirement, design, development, bugfix, and other. An empty name means the app shows its built-in label. Changing a category does not start a run.",
    inputSchema: { type: "object", properties: {} },
  },
  {
    name: "issue_category",
    annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
    description:
      "Set one issue's category. This does not queue a run, change status, or edit the category list.",
    inputSchema: {
      type: "object",
      properties: {
        id: { type: "string", description: "Issue id or T-key" },
        category_id: { type: "string" },
      },
      required: ["id", "category_id"],
    },
  },
  {
    name: "issue_status",
    annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
    description:
      "Set the issue status. Leaving backlog while an agent is assigned queues a run unless start is false. Set in_review when delivering a result. Do not set done just because a run finished; done means the work is accepted.",
    inputSchema: {
      type: "object",
      properties: {
        id: { type: "string" },
        status: { type: "string" },
        start: { type: "boolean" },
      },
      required: ["id", "status"],
    },
  },
];

function query(args) {
  const q = new URLSearchParams();
  if (args?.unscoped) q.set("unscoped", "1");
  if (args?.project_id) q.set("project_id", String(args.project_id));
  if (args?.status) q.set("status", String(args.status));
  if (args?.assignee_id) q.set("assignee_id", String(args.assignee_id));
  if (args?.category_id) q.set("category_id", String(args.category_id));
  const text = q.toString();
  return text ? `?${text}` : "";
}

async function runTool(name, args) {
  if (name === "issue_projects") {
    return JSON.stringify(await call("GET", "/v1/issue-board/projects"));
  }
  if (name === "issue_agents") {
    return JSON.stringify(await call("GET", "/v1/issue-board/agents"));
  }
  if (name === "issue_list") {
    return JSON.stringify(await call("GET", `/v1/issue-board/issues${query(args)}`));
  }
  if (name === "issue_get") {
    const id = String(args?.id ?? "").trim();
    if (!id) throw new Error("id is required");
    return JSON.stringify(await call("GET", `/v1/issue-board/issues/${encodeURIComponent(id)}`));
  }
  if (name === "issue_create") {
    const title = String(args?.title ?? "").trim();
    if (!title) throw new Error("title is required");
    return JSON.stringify(
      await call("POST", "/v1/issue-board/issues", {
        projectId: args?.project_id || null,
        title,
        description: args?.description || "",
        status: args?.status || null,
        priority: args?.priority || null,
        categoryId: args?.category_id || null,
        assigneeId: args?.assignee_id || null,
        start: args?.start,
        clientToken: args?.client_token || null,
        allowDuplicate: args?.allow_duplicate === true,
        actor: actor(),
      }),
    );
  }
  if (name === "issue_comment") {
    const id = String(args?.id ?? "").trim();
    if (!id) throw new Error("id is required");
    return JSON.stringify(
      await call("POST", `/v1/issue-board/issues/${encodeURIComponent(id)}/comments`, {
        body: String(args?.body ?? ""),
        actor: actor(),
      }),
    );
  }
  if (name === "issue_assign") {
    const id = String(args?.id ?? "").trim();
    if (!id) throw new Error("id is required");
    return JSON.stringify(
      await call("POST", `/v1/issue-board/issues/${encodeURIComponent(id)}/assign`, {
        assigneeId: args?.assignee_id || null,
        start: args?.start,
      }),
    );
  }
  if (name === "issue_project") {
    const id = String(args?.id ?? "").trim();
    if (!id) throw new Error("id is required");
    return JSON.stringify(
      await call("POST", `/v1/issue-board/issues/${encodeURIComponent(id)}/project`, {
        projectId: args?.project_id || null,
      }),
    );
  }
  if (name === "issue_categories") {
    return JSON.stringify(await call("GET", "/v1/issue-board/categories"));
  }
  if (name === "issue_category") {
    const id = String(args?.id ?? "").trim();
    const categoryId = String(args?.category_id ?? "").trim();
    if (!id) throw new Error("id is required");
    if (!categoryId) throw new Error("category_id is required");
    return JSON.stringify(
      await call("POST", `/v1/issue-board/issues/${encodeURIComponent(id)}/category`, {
        categoryId,
      }),
    );
  }
  if (name === "issue_status") {
    const id = String(args?.id ?? "").trim();
    if (!id) throw new Error("id is required");
    return JSON.stringify(
      await call("POST", `/v1/issue-board/issues/${encodeURIComponent(id)}/status`, {
        status: String(args?.status ?? ""),
        start: args?.start,
        actor: actor(),
      }),
    );
  }
  throw new Error(`unknown tool: ${name}`);
}

function send(msg) {
  writeSync(1, JSON.stringify(msg) + "\n");
}

function okResult(id, text) {
  send({
    jsonrpc: "2.0",
    id,
    result: { content: [{ type: "text", text: String(text) }], isError: false },
  });
}

function errResult(id, message) {
  send({
    jsonrpc: "2.0",
    id,
    result: { content: [{ type: "text", text: String(message) }], isError: true },
  });
}

async function handle(msg) {
  if (!msg || typeof msg !== "object") return;
  const { id, method, params } = msg;
  if (method === "initialize") {
    send({
      jsonrpc: "2.0",
      id,
      result: {
        protocolVersion: params?.protocolVersion || "2024-11-05",
        capabilities: { tools: {} },
        serverInfo: { name: "atlas-issues", version: "1.0.0" },
      },
    });
    return;
  }
  if (method === "notifications/initialized" || method === "initialized") return;
  if (method === "tools/list") {
    send({ jsonrpc: "2.0", id, result: { tools: TOOLS } });
    return;
  }
  if (method === "tools/call") {
    try {
      okResult(id, await runTool(params?.name, params?.arguments || {}));
    } catch (e) {
      errResult(id, e?.message || String(e));
    }
    return;
  }
  if (method === "ping") {
    send({ jsonrpc: "2.0", id, result: {} });
    return;
  }
  if (id !== undefined && id !== null) {
    send({
      jsonrpc: "2.0",
      id,
      error: { code: -32601, message: `Method not found: ${method}` },
    });
  }
}

const rl = createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on("line", (line) => {
  const trimmed = line.trim();
  if (!trimmed) return;
  try {
    void handle(JSON.parse(trimmed));
  } catch {
    /* keep the transport alive */
  }
});
