import type { MessageKey } from "@/i18n";

/** Stable host codes for the atlas-issues probe. */
export function issueMcpStatusKey(code: string): MessageKey {
  switch (code) {
    case "ready":
      return "issueBoard.mcp.code.ready";
    case "forbidden":
      return "issueBoard.mcp.code.forbidden";
    case "node_missing":
      return "issueBoard.mcp.code.node_missing";
    case "script_failed":
      return "issueBoard.mcp.code.script_failed";
    case "endpoint_missing":
      return "issueBoard.mcp.code.endpoint_missing";
    case "tools_missing":
      return "issueBoard.mcp.code.tools_missing";
    default:
      return "issueBoard.mcp.code.handshake_failed";
  }
}

/** What reconnect did to the open chat. Empty means it was not attempted. */
export function issueMcpLiveKey(live: string): MessageKey | null {
  switch (live) {
    case "hot":
      return "issueBoard.mcp.live.hot";
    case "respawn":
      return "issueBoard.mcp.live.respawn";
    case "deferred":
      return "issueBoard.mcp.live.deferred";
    case "none":
      return "issueBoard.mcp.live.none";
    case "failed":
      return "issueBoard.mcp.live.failed";
    default:
      return null;
  }
}
