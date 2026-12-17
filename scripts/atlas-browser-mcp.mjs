#!/usr/bin/env node
/**
 * atlas-browser MCP — one active page among explicitly approved windows.
 *
 * The host injects this script into a local interactive Atlas session and
 * passes GROK_APP_BROWSER_URL plus GROK_APP_BROWSER_TOKEN. Those values are
 * the loopback route and a connection token. They are not the session API
 * token, and this process never reads the endpoint file.
 *
 * stdout is JSON-RPC frames only. Diagnostics go to stderr and never include
 * the token, form values, or page text.
 */

import { randomUUID } from "node:crypto";
import { createInterface } from "node:readline";
import { pathToFileURL } from "node:url";

const URL_ENV = "GROK_APP_BROWSER_URL";
const TOKEN_ENV = "GROK_APP_BROWSER_TOKEN";

const windowId = { type: "string", pattern: "^v[0-9]+$", description: "Opaque ID from browser_windows." };
const TOOLS = [
  {
    name: "browser_windows",
    description: "List only windows approved for this chat, including the active window and opener IDs.",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
  },
  {
    name: "browser_window_status",
    description: "Check one approved window, defaulting to the active one.",
    inputSchema: { type: "object", properties: { windowId }, additionalProperties: false },
  },
  {
    name: "browser_wait_window",
    description: "Wait for an approved independent popup. Without an ID an existing popup can match.",
    inputSchema: { type: "object", properties: { windowId, timeoutMs: { type: "integer", minimum: 0, maximum: 10000 } }, additionalProperties: false },
  },
  {
    name: "browser_switch_window",
    description: "Focus an approved window, making it the sole target. Take a new snapshot before interacting.",
    inputSchema: { type: "object", properties: { windowId }, required: ["windowId"], additionalProperties: false },
  },
  {
    name: "browser_close_window",
    description: "Request closure of an explicitly trusted independent popup only when requested by the user. Recheck browser_windows.",
    inputSchema: { type: "object", properties: { windowId }, required: ["windowId"], additionalProperties: false },
  },
  {
    name: "browser_status",
    description:
      "Report whether this chat may use the approved page. If switchingToPopup is true, wait and recheck status. Use browser_windows for approved independent windows. Only the active window accepts page tools. Take a new snapshot after a switch. Unbound and paused results omit page contents. Do not guess a title or URL.",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
  },
  {
    name: "browser_snapshot",
    description:
      "Read a redacted outline of the approved page. Refs die after a write, a navigation, or a newer snapshot. If truncated is true, call again with the returned cursor. Never reuse an old ref.",
    inputSchema: {
      type: "object",
      additionalProperties: false,
      properties: {
        scope: { type: "string", enum: ["interactive", "page"] },
        cursor: { type: "string" },
        limit: { type: "integer", minimum: 1, maximum: 80 },
      },
    },
  },
  {
    name: "browser_wait",
    description:
      "Wait until visible text, a named element, its absence, or the path matches. A click receipt is not proof. On timeout, read one fresh snapshot before deciding.",
    inputSchema: {
      type: "object",
      additionalProperties: false,
      required: ["condition"],
      properties: {
        condition: {
          type: "object",
          additionalProperties: false,
          required: ["type"],
          properties: {
            type: {
              type: "string",
              enum: ["text_visible", "element_visible", "element_absent", "path_equals"],
            },
            text: { type: "string", maxLength: 200 },
            role: { type: "string", maxLength: 40 },
            name: { type: "string", maxLength: 120 },
            path: { type: "string", maxLength: 200 },
          },
        },
        timeoutMs: { type: "integer", minimum: 200, maximum: 15000 },
      },
    },
  },
  {
    name: "browser_navigate",
    description:
      "Open a path on the already approved origin. The path must start with a single slash. Other sites are refused.",
    inputSchema: {
      type: "object",
      additionalProperties: false,
      required: ["path"],
      properties: { path: { type: "string", maxLength: 200 } },
    },
  },
  {
    name: "browser_fill",
    description:
      "Type into a non-sensitive text control from the latest snapshot. The result does not echo the text. Take a new snapshot before the next click.",
    inputSchema: {
      type: "object",
      additionalProperties: false,
      required: ["snapshotId", "ref", "text"],
      properties: {
        snapshotId: { type: "string" },
        ref: { type: "string" },
        text: { type: "string", maxLength: 2048 },
      },
    },
  },
  {
    name: "browser_press",
    description:
      "Send one synthetic Enter to a visible single-line text input with a keyboard handler. After browser_fill, take a NEW snapshot and supply the exact expectedText. Pin windowId for popups. Terminal broadcasts may affect all connected terminals and require explicit approval. Dispatch is not proof of submission. Never retry automatically or infer command success.",
    inputSchema: {
      type: "object",
      additionalProperties: false,
      required: ["snapshotId", "ref", "key", "expectedText"],
      properties: {
        snapshotId: { type: "string" },
        ref: { type: "string" },
        key: { type: "string", enum: ["Enter"] },
        expectedText: { type: "string", minLength: 1, maxLength: 2048 },
      },
    },
  },
  {
    name: "browser_click",
    description:
      "Click one ref from the latest snapshot. The host asks before each click unless this chat has explicit trusted mode for this tab and site. If the outcome is unknown, do not click again.",
    inputSchema: {
      type: "object",
      additionalProperties: false,
      required: ["snapshotId", "ref"],
      properties: {
        snapshotId: { type: "string" },
        ref: { type: "string" },
      },
    },
  },
  {
    name: "browser_select",
    description: "Choose an option in a native select. Both refs must come from the same snapshot.",
    inputSchema: {
      type: "object",
      additionalProperties: false,
      required: ["snapshotId", "ref", "optionRef"],
      properties: {
        snapshotId: { type: "string" },
        ref: { type: "string" },
        optionRef: { type: "string" },
      },
    },
  },
  {
    name: "browser_scroll",
    description: "Scroll the approved page by 1 to 3 screens.",
    inputSchema: {
      type: "object",
      additionalProperties: false,
      required: ["direction", "screens"],
      properties: {
        direction: { type: "string", enum: ["up", "down"] },
        screens: { type: "integer", minimum: 1, maximum: 3 },
      },
    },
  },
];

// For a page tool the ID is a guard, never an implicit focus change.
for (const tool of TOOLS) {
  if (["browser_snapshot", "browser_wait", "browser_navigate", "browser_fill", "browser_click",
    "browser_press", "browser_select", "browser_scroll"].includes(tool.name)) {
    tool.inputSchema.properties.windowId = { ...windowId, description: "Must match the active window. Use browser_switch_window first." };
  }
}

function env(name) {
  return String(process.env[name] ?? "").trim();
}

function diag(message) {
  process.stderr.write(`atlas-browser: ${message}\n`);
}

function send(message) {
  process.stdout.write(`${JSON.stringify(message)}\n`);
}

export function toolNames() {
  return TOOLS.map((tool) => tool.name);
}

export function schemasRejectExtraFields() {
  return TOOLS.every((tool) => tool.inputSchema.additionalProperties === false);
}

function validate(name, args) {
  const tool = TOOLS.find((item) => item.name === name);
  if (!tool) return "unknown tool";
  if (args == null || typeof args !== "object" || Array.isArray(args)) return "arguments must be an object";
  const properties = tool.inputSchema.properties || {};
  for (const key of Object.keys(args)) {
    if (!Object.prototype.hasOwnProperty.call(properties, key)) return `unexpected argument ${key}`;
  }
  for (const key of tool.inputSchema.required || []) {
    if (args[key] == null || args[key] === "") return `missing ${key}`;
  }
  if ("windowId" in args && (typeof args.windowId !== "string" || !/^v[0-9]+$/.test(args.windowId))) {
    return "invalid windowId";
  }
  if (name === "browser_wait_window" && "timeoutMs" in args &&
      (!Number.isInteger(args.timeoutMs) || args.timeoutMs < 0 || args.timeoutMs > 10000)) {
    return "invalid timeoutMs";
  }
  if (name === "browser_press") {
    if (args.key !== "Enter") return "only Enter is supported";
    if (typeof args.expectedText !== "string" || !args.expectedText.trim() ||
        Buffer.byteLength(args.expectedText) > 2048 || /[\u0000-\u001f\u007f-\u009f\u2028-\u202e\u2066-\u2069]/u.test(args.expectedText)) {
      return "expectedText must be a single non-empty line";
    }
  }
  if (name === "browser_wait") {
    const condition = args.condition;
    if (!condition || typeof condition !== "object" || Array.isArray(condition)) {
      return "condition must be an object";
    }
    const allowed = new Set(["type", "text", "role", "name", "path"]);
    for (const key of Object.keys(condition)) {
      if (!allowed.has(key)) return `unexpected condition field ${key}`;
    }
    const kinds = new Set(["text_visible", "element_visible", "element_absent", "path_equals"]);
    if (!kinds.has(condition.type)) return "unsupported wait condition";
  }
  return "";
}

async function postAction(tool, args, actionId) {
  const url = env(URL_ENV).replace(/\/+$/, "");
  const token = env(TOKEN_ENV);
  if (!url || !token) {
    throw Object.assign(new Error("browser tools are not connected to this chat"), {
      toolError: true,
    });
  }
  const response = await fetch(`${url}/v1/browser/actions`, {
    method: "POST",
    redirect: "error",
    signal: AbortSignal.timeout(60_000),
    headers: {
      "content-type": "application/json",
      authorization: `Bearer ${token}`,
    },
    body: JSON.stringify({ v: 1, actionId, tool, args: args || {} }),
  });
  const text = await response.text();
  let payload = null;
  try {
    payload = text ? JSON.parse(text) : null;
  } catch {
    payload = null;
  }
  if (!response.ok) {
    const error = new Error(payload?.safeMessage || `browser host returned HTTP ${response.status}`);
    error.toolError = response.status < 500;
    throw error;
  }
  if (!payload || payload.status === "error" || payload.ok === false) {
    const parts = [payload?.code, payload?.safeMessage, payload?.nextStep].filter(Boolean);
    if (payload?.data) parts.push(JSON.stringify(payload.data));
    const error = new Error(parts.join("\n") || "browser action failed");
    error.toolError = true;
    throw error;
  }
  return JSON.stringify(payload.data ?? {});
}

export async function callTool(name, args, deps = {}) {
  const problem = validate(name, args || {});
  if (problem) {
    const error = new Error(problem);
    error.toolError = true;
    throw error;
  }
  const actionId = deps.actionId || randomUUID();
  const post = deps.post || postAction;
  try {
    return await post(name, args || {}, actionId);
  } catch (error) {
    if (error?.toolError || deps.retry === false) throw error;
    if (!["browser_status", "browser_wait", "browser_snapshot"].includes(name)) {
      throw new Error("OUTCOME_UNKNOWN: check the page before continuing. Do not repeat the write.");
    }
    return post(name, args || {}, actionId);
  }
}

export async function handleMessage(message, deps = {}) {
  if (!message || typeof message !== "object") return null;
  const { id, method, params } = message;
  if (method === "initialize") {
    return {
      jsonrpc: "2.0",
      id,
      result: {
        protocolVersion: params?.protocolVersion || "2025-06-18",
        capabilities: { tools: {} },
        serverInfo: { name: "atlas-browser", version: "1.0.0" },
      },
    };
  }
  if (method === "notifications/initialized" || method === "initialized") return null;
  if (method === "tools/list") {
    return { jsonrpc: "2.0", id, result: { tools: TOOLS } };
  }
  if (method === "tools/call") {
    try {
      const text = await callTool(params?.name, params?.arguments || {}, deps);
      return {
        jsonrpc: "2.0",
        id,
        result: { content: [{ type: "text", text }], isError: false },
      };
    } catch (error) {
      return {
        jsonrpc: "2.0",
        id,
        result: {
          content: [{ type: "text", text: String(error?.message || error) }],
          isError: true,
        },
      };
    }
  }
  if (method === "ping") return { jsonrpc: "2.0", id, result: {} };
  if (id !== undefined && id !== null) {
    return {
      jsonrpc: "2.0",
      id,
      error: { code: -32601, message: `Method not found: ${method}` },
    };
  }
  return null;
}

const isDirect =
  process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href;

if (isDirect || process.env.ATLAS_BROWSER_MCP_MAIN === "1") {
  const input = createInterface({ input: process.stdin, crlfDelay: Infinity });
  input.on("line", (line) => {
    const trimmed = line.trim();
    if (!trimmed) return;
    let message = null;
    try {
      message = JSON.parse(trimmed);
    } catch {
      diag("ignored a malformed frame");
      return;
    }
    void handleMessage(message).then((frame) => {
      if (frame) send(frame);
    });
  });
}
