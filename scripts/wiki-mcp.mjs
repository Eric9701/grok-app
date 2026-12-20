#!/usr/bin/env node
/**
 * Read-only knowledge-base MCP. The host owns the files; this process only
 * forwards tools to the loopback API. The token stays in the endpoint file.
 *
 * GROK_APP_WIKI_ENDPOINT  path to session-api.json ({url, token})
 * WIKI_PROJECT_CWD        default cwd passed to wiki_search
 */

import { readFileSync, writeSync } from "node:fs";
import { createInterface } from "node:readline";

const ENDPOINT_ENV = "GROK_APP_WIKI_ENDPOINT";
const CWD_ENV = "WIKI_PROJECT_CWD";

function env(name) {
  return String(process.env[name] ?? "").trim();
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

async function call(path) {
  const { url, token } = endpoint();
  const res = await fetch(`${url}${path}`, {
    method: "GET",
    headers: { "x-grok-token": token },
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
    name: "wiki_list",
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
    description:
      "List pages in the agent-default personal knowledge base. Pass nextOffset as offset until null. Read only.",
    inputSchema: { type: "object", properties: {
      offset: { type: "integer", minimum: 0 },
      limit: { type: "integer", minimum: 1, maximum: 400 },
    } },
  },
  {
    name: "wiki_search",
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
    description:
      "Keyword search of the agent-default knowledge base. Pass cwd to prefer pages for that project. Stale pages are hidden unless include_stale is true. Read only.",
    inputSchema: {
      type: "object",
      properties: {
        query: { type: "string" },
        cwd: { type: "string", description: "Project directory. Defaults to WIKI_PROJECT_CWD." },
        type: { type: "string", description: "Page type, such as pitfall or decision." },
        include_stale: { type: "boolean" },
        limit: { type: "number" },
      },
      required: ["query"],
    },
  },
  {
    name: "wiki_read",
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
    description:
      "Read one wiki/*.md page from the agent-default knowledge base. Paths outside wiki/ are rejected.",
    inputSchema: {
      type: "object",
      properties: {
        path: { type: "string", description: "Path under wiki/, ending in .md." },
      },
      required: ["path"],
    },
  },
];

function searchPath(args) {
  const q = new URLSearchParams();
  q.set("q", String(args?.query ?? ""));
  const cwd = String(args?.cwd ?? "").trim() || env(CWD_ENV);
  if (cwd) q.set("cwd", cwd);
  if (args?.type) q.set("type", String(args.type));
  if (args?.include_stale === true) q.set("include_stale", "true");
  if (args?.limit) q.set("limit", String(args.limit));
  return `/v1/wiki/search?${q.toString()}`;
}

async function runTool(name, args) {
  if (name === "wiki_list") {
    const q = new URLSearchParams();
    if (args?.offset != null) q.set("offset", String(args.offset));
    if (args?.limit != null) q.set("limit", String(args.limit));
    return JSON.stringify(await call("/v1/wiki/list" + (q.size ? "?" + q : "")));
  }
  if (name === "wiki_search") {
    const query = String(args?.query ?? "").trim();
    if (!query) throw new Error("query is required");
    return JSON.stringify(await call(searchPath(args)));
  }
  if (name === "wiki_read") {
    const path = String(args?.path ?? "").trim();
    if (!path) throw new Error("path is required");
    const q = new URLSearchParams();
    q.set("path", path);
    return JSON.stringify(await call(`/v1/wiki/read?${q.toString()}`));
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
        serverInfo: { name: "atlas-wiki", version: "1.0.0" },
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
