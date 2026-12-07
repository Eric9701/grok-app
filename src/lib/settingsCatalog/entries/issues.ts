import type { SettingsEntry } from "../types";

/** Settings → 任务配置. Agents and the local MCP snippet. */
export const ISSUE_ENTRIES: readonly SettingsEntry[] = [
  {
    id: "issues.agents",
    section: "issues",
    anchorId: "settings-anchor-issueAgents",
    labelKey: "issueBoard.agents",
    descKeys: ["issueBoard.settingsAgentsDesc", "issueBoard.newAgent"],
    keywords: ["agent", "assignee", "runtime", "model", "智能体", "任務", "任务"],
  },
  {
    id: "issues.mcp",
    section: "issues",
    anchorId: "settings-anchor-issueMcp",
    labelKey: "issueBoard.mcp",
    descKeys: [
      "issueBoard.mcpHint",
      "issueBoard.mcp.client.cursor",
      "issueBoard.mcp.client.codex",
      "issueBoard.mcp.client.claude",
    ],
    keywords: ["mcp", "cursor", "codex", "claude", "atlas-issues", "atlas-issue-codex", "任务配置"],
  },
];
