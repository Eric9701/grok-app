// Snapshot only tools/list from the packaged servers. No tool is invoked.
// Refresh with node scripts/mcp-tool-catalog.mjs --write [path/to/tabularis].
import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";

const target = new URL("../src-tauri/src/mcp-tool-catalog.json", import.meta.url);
const scripts = {
  "atlas-browser": "atlas-browser",
  "atlas-terminal": "atlas-terminal",
  "atlas-issues": "issue-board",
  "atlas-wiki": "wiki",
  "pr-monitor": "pr-monitor",
};

function list(command, args, env) {
  const request = JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list", params: {} });
  const child = spawnSync(command, args, {
    input: request + "\n", encoding: "utf8", windowsHide: true, timeout: 10000, env,
  });
  if (child.error) throw child.error;
  assert.equal(child.status, 0, child.stderr);
  const { result } = JSON.parse(child.stdout.trim());
  assert.ok(result.tools.length);
  return result.tools;
}

const catalog = {};
for (const [name, script] of Object.entries(scripts)) {
  const file = fileURLToPath(new URL("./" + script + "-mcp.mjs", import.meta.url));
  catalog[name] = list(process.execPath, [file], process.env);
}
const write = process.argv[2] === "--write";
const before = write && process.argv[3] ? {} : JSON.parse(readFileSync(target, "utf8"));
const binary = process.argv[3];
if (binary) {
  const root = resolve(tmpdir());
  const dir = mkdtempSync(join(root, "atlas-tabularis-schema-"));
  try {
    catalog.tabularis = list(binary, ["--mcp"], { ...process.env, TABULARIS_DATA_DIR: dir });
  } finally {
    assert.equal(dirname(resolve(dir)), root);
    rmSync(dir, { recursive: true, force: true });
  }
} else {
  catalog.tabularis = before.tabularis;
}
assert.ok(catalog.tabularis.some(tool => tool.name === "list_connections"));
if (write) writeFileSync(target, JSON.stringify(catalog, null, 2) + "\n");
else assert.deepEqual(catalog, before, "MCP definitions changed. Refresh the tool catalog.");
for (const [name, tools] of Object.entries(catalog)) console.log(name, tools.length);
