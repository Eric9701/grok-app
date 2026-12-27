import assert from "node:assert/strict";
import { test } from "node:test";
import { createServer } from "node:http";
import { readFileSync } from "node:fs";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { call, tools } from "./atlas-terminal-mcp.mjs";

test("no login, write or approval capability, redirects and malformed inputs rejected", async () => {
  assert.deepEqual(tools.map(t => t.name), ["terminal_connect", "terminal_list", "terminal_status", "terminal_read", "terminal_wait", "terminal_propose", "terminal_batch",
    "sftp_sessions","sftp_list","sftp_stat","sftp_upload","sftp_download","sftp_mkdir","sftp_rename",
    "sftp_delete","sftp_transfer_status","sftp_cancel","sftp_batch_upload","terminal_stop"]);
  const env = { GROK_APP_TERMINAL_URL: "http://127.0.0.1:7890", GROK_APP_TERMINAL_TOKEN: "test" };
  let calls = 0;
  const send = () => { calls++; throw Error(); };
  const args = { terminalId: "one", cursor: 0, command: "pwd" };
  for (const bad of [{ action: "approve" }, { command: "a\rb" }, { command: "a\n" }, { command: "\u202ea" }, { cursor: -1 }, { requestId: "id" }]) {
    await assert.rejects(call("terminal_propose", { ...args, ...bad }, env, send));
  }
  await assert.rejects(call("terminal_approve", {}, env, send));
  await assert.rejects(call("terminal_list", {}, { ...env, GROK_APP_TERMINAL_URL: "https://example.net" }, send));
  assert.equal(calls, 0);
  await assert.rejects(call("terminal_propose", args, env, send));
  assert.equal(calls, 1);
});

test("stdio bridge carries an explicitly approved command through a simulated gateway", async t => {
  let decision = "idle";
  let output = "";
  let cursor = 0;
  const requests = [];
  const gateway = createServer(async (req, res) => {
    assert.equal(req.url, "/v1/terminal/actions");
    assert.equal(req.headers.authorization, "Bearer dummy");
    let body = "";
    for await (const chunk of req) body += chunk;
    const msg = JSON.parse(body);
    requests.push(msg);
    if (msg.action === "terminal_propose") {
      decision = "pending";
      cursor++;
    }
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify({ terminalId: "demo", cursor, decision, output }));
  });
  await new Promise(resolve => gateway.listen(0, "127.0.0.1", resolve));
  const child = spawn(process.execPath, [fileURLToPath(new URL("./atlas-terminal-mcp.mjs", import.meta.url))], {
    env: { ...process.env, GROK_APP_TERMINAL_URL: "http://127.0.0.1:" + gateway.address().port, GROK_APP_TERMINAL_TOKEN: "dummy" },
    stdio: ["pipe", "pipe", "inherit"],
  });
  t.after(() => { child.kill(); gateway.close(); gateway.closeAllConnections(); });
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  async function rpc(method, params) {
    child.stdin.write(JSON.stringify({ id: 1, jsonrpc: "2.0", method, params }) + "\n");
    return JSON.parse((await lines.next()).value).result;
  }
  async function tool(name, args) {
    const res = await rpc("tools/call", { name, arguments: { terminalId: "demo", ...args } });
    return JSON.parse(res.content[0].text);
  }
  assert.equal((await rpc("initialize", {})).serverInfo.name, "atlas-terminal");
  // Windows registers these tools before the stdio process starts.
  const catalog = JSON.parse(readFileSync(new URL("../src-tauri/src/mcp-tool-catalog.json", import.meta.url), "utf8"));
  const listed = (await rpc("tools/list", {})).tools;
  assert.deepEqual(catalog["atlas-terminal"], listed, "Refresh with node scripts/mcp-tool-catalog.mjs --write");
  const proposed = await tool("terminal_propose", { command: "cd /opt && pwd", cursor: 0 });
  assert.equal(proposed.decision, "pending");
  assert.equal(proposed.output, "");
  assert.deepEqual(requests[0], { action: "terminal_propose", terminalId: "demo", command: "cd /opt && pwd", cursor: 0 });
  // A decision can come only from the host, not via an MCP request.
  decision = "sent";
  output = "/opt";
  cursor++;
  const next = await tool("terminal_wait", { cursor: proposed.cursor });
  assert.equal(next.output, "/opt");
  assert.equal(next.decision, "sent");
  assert.equal(requests.length, 2);
});

test("busy shells keep sharing and do not automatically replay the proposal", async () => {
  const env = { GROK_APP_TERMINAL_URL: "http://127.0.0.1:7890", GROK_APP_TERMINAL_TOKEN: "test" };
  let count = 0;
  const result = await call("terminal_propose", { terminalId: "a", cursor: 3, command: "pwd" }, env, async () => {
    count++;
    return { json: async () => ({ error: "TERMINAL_BUSY" }) };
  });
  assert.equal(count, 1);
  assert.match(result.nextStep, /terminal_status/);
  assert.match(tools.find(t => t.name === "terminal_stop").description, /Only the user can revoke/);
});

test("a stale grant prompts rediscovery without resending the command", async () => {
  const env = { GROK_APP_TERMINAL_URL: "http://127.0.0.1:7890", GROK_APP_TERMINAL_TOKEN: "test" };
  let count = 0;
  const result = await call("terminal_propose", { terminalId: "old", cursor: 3, command: "pwd" }, env, async () => {
    count++;
    return { json: async () => ({ error: "NOT_BOUND" }) };
  });
  assert.equal(count, 1);
  assert.equal(result.error, "NOT_BOUND");
  assert.match(result.nextStep, /terminal_list/);
});

test("a connection request passes only a saved name, never a host or login data", async () => {
  const env = { GROK_APP_TERMINAL_URL: "http://127.0.0.1:7890", GROK_APP_TERMINAL_TOKEN: "test" };
  let calls = 0;
  async function send(_url, init) {
    calls++;
    assert.deepEqual(JSON.parse(init.body), {action: "terminal_connect", name: "test"});
    return {json: async () => ({status:"pending"})};
  }
  for (const bad of [{host:"x"},{password:"x"},{command:"pwd"},{name:""}]) {
    await assert.rejects(call("terminal_connect", {name:"test",...bad}, env, send));
  }
  assert.equal((await call("terminal_connect", {name:"test"}, env, send)).status, "pending");
  assert.equal(calls, 1);
});

test("batch dispatches concurrently, preserves target order and never repeats failures", async () => {
  const env = { GROK_APP_TERMINAL_URL: "http://127.0.0.1:7890", GROK_APP_TERMINAL_TOKEN: "test" };
  const targets = ["one", "two", "three"].map((terminalId, cursor) => ({ terminalId, cursor, command: "pwd" }));
  const calls = [];
  let release;
  const gate = new Promise(resolve => { release = resolve; });
  const task = call("terminal_batch", {action:"terminal_propose", targets}, env, async (_url, init) => {
    const req = JSON.parse(init.body);
    calls.push(req);
    if (req.terminalId === "one") await gate;
    if (req.terminalId === "two") throw Error("timeout");
    return { json: async () => req.terminalId === "three" ? {error:"NOT_BOUND"} : {decision:"pending"} };
  });
  assert.deepEqual(calls, targets.map(t => ({action:"terminal_propose", ...t})));
  release();
  const {results} = await task;
  assert.deepEqual(results.map(r => [r.terminalId, r.error ?? r.decision]),
    [["one","pending"], ["two","UNAVAILABLE"], ["three","NOT_BOUND"]]);
  assert.equal(calls.length, 3);
});

test("invalid batches never dispatch even a valid first proposal", async () => {
  const env = { GROK_APP_TERMINAL_URL: "http://127.0.0.1:7890", GROK_APP_TERMINAL_TOKEN: "test" };
  const a = {terminalId:"one", cursor:2, command:"pwd"};
  const b = {...a, terminalId:"two"};
  let calls = 0;
  for (const patch of [
    {targets:[]}, {targets:[a,a]}, {targets:[a,{...b,command:"ls\n"}]},
    {targets:[a,{...b,approve:true}]}, {targets:[a,{...b,cursor:-1}]},
    {targets:Array.from({length:9}, (_,i) => ({...a, terminalId:String(i)}))},
    {action:"terminal_connect"}, {action:"terminal_batch"}, {action:"terminal_stop",targets:[{terminalId:"one"}]},
    {action:"terminal_read"}, {approve:true},
  ]) {
    await assert.rejects(call("terminal_batch", {action:"terminal_propose",targets:[a,b],...patch}, env, () => { calls++; }));
  }
  assert.equal(calls, 0);
});

test("SFTP only proposes base names to explicitly shared destinations",async()=>{
  const env = { GROK_APP_TERMINAL_URL: "http://127.0.0.1:7890", GROK_APP_TERMINAL_TOKEN: "test" };
  const calls=[];
  const send=async (_,init)=>{
    calls.push(JSON.parse(init.body));
    return {json:async()=>({status:"pending"})};
  };
  for(const bad of [{name:"../a"},{name:"C:\\secrets"},{approve:true},{local:"a"},{overwrite:true},{dir:"/"}]){
    await assert.rejects(call("sftp_upload",{shareId:"a",name:"build.jar",...bad},env,send));
  }
  await assert.rejects(call("sftp_batch_upload",{shareIds:["a","a"],name:"build.jar"},env,send));
  await assert.rejects(call("sftp_batch_upload",{shareIds:["a",""],name:"build.jar"},env,send));
  assert.equal(calls.length,0);
  const result=await call("sftp_batch_upload",{shareIds:["a","b"],name:"build.jar"},env,send);
  assert.deepEqual(calls,["a","b"].map(shareId=>({action:"sftp_upload",shareId,name:"build.jar"})));
  assert.deepEqual(result.results.map(r=>r.status),["pending","pending"]);
});
