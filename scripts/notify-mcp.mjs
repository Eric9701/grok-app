#!/usr/bin/env node
/**
 * WeCom proactive-send MCP. This process only forwards tools to the loopback
 * API. The token stays in the endpoint file; bot secrets never leave the host.
 *
 * GROK_APP_NOTIFY_ENDPOINT  path to session-api.json ({url, token})
 */

import { readFileSync, writeSync } from "node:fs";
import { createInterface } from "node:readline";

const ENDPOINT_ENV = "GROK_APP_NOTIFY_ENDPOINT";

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

async function call(path, { method = "GET", body } = {}) {
  const { url, token } = endpoint();
  const res = await fetch(`${url}${path}`, {
    method,
    headers: {
      "x-grok-token": token,
      ...(body ? { "content-type": "application/json" } : {}),
    },
    body: body ? JSON.stringify(body) : undefined,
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

const REACH =
  "The person or group must have messaged this bot at least once. Personal WeChat is not connected; do not promise to send from a personal WeChat account.";

const TOOLS = [
  {
    name: "notify_channels",
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: true },
    description:
      "List WeCom bots that can send a proactive markdown message. Read only. Personal WeChat is not connected.",
    inputSchema: { type: "object", properties: {} },
  },
  {
    name: "notify_targets",
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
    description:
      "List known chats for one WeCom bot (note, chat id, direct or group, last active). Use this to turn a person's note into a send target. Omit channel to use the default bot. " +
      REACH,
    inputSchema: {
      type: "object",
      properties: {
        channel: {
          type: "string",
          description: "Bot instance id or name. Omit for the default WeCom bot.",
        },
      },
    },
  },
  {
    name: "notify_send",
    annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: true },
    description:
      "Send markdown from a WeCom bot to one known chat. Match the note exactly, or pass the chat id from notify_targets. If the note is missing or not unique, the result lists candidates and nothing is sent. " +
      REACH +
      " If the bot is offline the call fails immediately and does not queue.",
    inputSchema: {
      type: "object",
      properties: {
        channel: {
          type: "string",
          description: "Bot instance id or name, such as default. Omit for the default bot.",
        },
        target: {
          type: "string",
          description: "Exact note or chat id from notify_targets.",
        },
        text: { type: "string", description: "Markdown body to send." },
      },
      required: ["target", "text"],
    },
  },
];

async function runTool(name, args) {
  if (name === "notify_channels") {
    return JSON.stringify(await call("/v1/remote-im/channels"));
  }
  if (name === "notify_targets") {
    const q = new URLSearchParams();
    const channel = String(args?.channel ?? "").trim();
    if (channel) q.set("channel", channel);
    const suffix = q.toString();
    return JSON.stringify(
      await call(`/v1/remote-im/targets${suffix ? `?${suffix}` : ""}`),
    );
  }
  if (name === "notify_send") {
    const target = String(args?.target ?? "").trim();
    const text = String(args?.text ?? "").trim();
    if (!target) throw new Error("target is required");
    if (!text) throw new Error("text is required");
    const channel = String(args?.channel ?? "").trim();
    return JSON.stringify(
      await call("/v1/remote-im/notify", {
        method: "POST",
        body: { channel: channel || undefined, target, text },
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
        serverInfo: { name: "atlas-notify", version: "1.0.0" },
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
