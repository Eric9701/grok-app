import assert from "node:assert/strict";
import test from "node:test";

import { callTool, handleMessage, schemasRejectExtraFields, toolNames } from "./atlas-browser-mcp.mjs";

test("lists the first-version tools and rejects extra fields", async () => {
  const listed = await handleMessage({ jsonrpc: "2.0", id: 1, method: "tools/list" });
  assert.deepEqual(
    listed.result.tools.map((tool) => tool.name),
    toolNames(),
  );
  assert.equal(schemasRejectExtraFields(), true);
  assert.equal(listed.result.tools.some((tool) => tool.inputSchema.additionalProperties !== false), false);
});

test("browser_press accepts only one Enter and never retries a transport failure", async () => {
  let calls = 0;
  const post = async () => { calls++; throw new Error("timeout"); };
  const args = { snapshotId:"s", ref:"e2", windowId:"v11", key:"Enter", expectedText:"demo" };
  for (const bad of [{key:"Tab"}, {expectedText:"x\ny"}, {expectedText:""}, {windowId:"main"}]) {
    await assert.rejects(callTool("browser_press", {...args,...bad}, {post}));
  }
  assert.equal(calls,0);
  await assert.rejects(callTool("browser_press", args, {post}), /OUTCOME_UNKNOWN/);
  assert.equal(calls,1);
});

test("window tools accept opaque IDs only and pin page actions to a window", async () => {
  for (const name of ["browser_windows", "browser_window_status", "browser_wait_window", "browser_switch_window", "browser_close_window"]) {
    assert.ok(toolNames().includes(name));
  }
  let calls = 0;
  const post = async (_, args) => { calls++; return JSON.stringify(args); };
  for (const [tool, args] of [
    ["browser_close_window", {}], ["browser_switch_window", {windowId:"main"}],
    ["browser_wait_window", {timeoutMs:20000}], ["browser_windows", {sessionId:"other"}],
  ]) {
    await assert.rejects(callTool(tool, args, {post}));
  }
  assert.equal(calls, 0);
  const args = {windowId: "v2"};
  assert.equal(await callTool("browser_snapshot", args, {post}), JSON.stringify(args));
});

test("initialize and unknown methods stay on stdout-shaped frames", async () => {
  const hello = await handleMessage({
    jsonrpc: "2.0",
    id: 2,
    method: "initialize",
    params: { protocolVersion: "2025-06-18" },
  });
  assert.equal(hello.result.serverInfo.name, "atlas-browser");
  assert.equal(hello.result.protocolVersion, "2025-06-18");
  const missing = await handleMessage({ jsonrpc: "2.0", id: 3, method: "resources/list" });
  assert.equal(missing.error.code, -32601);
});

test("illegal parameters become a tool error and do not call the host", async () => {
  let calls = 0;
  const frame = await handleMessage(
    {
      jsonrpc: "2.0",
      id: 4,
      method: "tools/call",
      params: { name: "browser_fill", arguments: { snapshotId: "s", ref: "e1", text: "a", extra: true } },
    },
    {
      post() {
        calls += 1;
        return Promise.resolve("{}");
      },
    },
  );
  assert.equal(frame.result.isError, true);
  assert.match(frame.result.content[0].text, /unexpected argument/);
  assert.equal(calls, 0);
});

test("a transport failure retries the same action id once", async () => {
  const ids = [];
  let attempt = 0;
  const text = await callTool(
    "browser_status",
    {},
    {
      actionId: "a-same",
      post(_tool, _args, actionId) {
        ids.push(actionId);
        attempt += 1;
        if (attempt === 1) return Promise.reject(new Error("socket hang up"));
        return Promise.resolve('{"state":"unbound"}');
      },
    },
  );
  assert.equal(text, '{"state":"unbound"}');
  assert.deepEqual(ids, ["a-same", "a-same"]);
});

test("a host tool error is not sent twice", async () => {
  let calls = 0;
  await assert.rejects(
    () =>
      callTool(
        "browser_click",
        { snapshotId: "s", ref: "e1" },
        {
          post() {
            calls += 1;
            const error = new Error("OUTCOME_UNKNOWN");
            error.toolError = true;
            throw error;
          },
        },
      ),
    /OUTCOME_UNKNOWN/,
  );
  assert.equal(calls, 1);
});

test("a lost reply never retries a browser write", async () => {
  let calls = 0;
  await assert.rejects(callTool("browser_click", { snapshotId: "s", ref: "e1" }, {
    async post() {
      calls++;
      throw new Error("connection closed");
    },
  }), /OUTCOME_UNKNOWN/);
  assert.equal(calls, 1);
});
