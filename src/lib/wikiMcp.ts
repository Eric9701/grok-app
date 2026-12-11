import type { MessageKey } from "@/i18n";

/** Stable host codes for the atlas-wiki probe. */
export function wikiMcpStatusKey(code: string): MessageKey {
  switch (code) {
    case "ready":
      return "wiki.mcp.code.ready";
    case "forbidden":
      return "wiki.mcp.code.forbidden";
    case "no_default":
      return "wiki.mcp.code.no_default";
    case "node_missing":
      return "wiki.mcp.code.node_missing";
    case "script_failed":
      return "wiki.mcp.code.script_failed";
    case "endpoint_missing":
      return "wiki.mcp.code.endpoint_missing";
    case "tools_missing":
      return "wiki.mcp.code.tools_missing";
    default:
      return "wiki.mcp.code.handshake_failed";
  }
}

/** What reconnect did to the open chat. Empty means it was not attempted. */
export function wikiMcpLiveKey(live: string): MessageKey | null {
  switch (live) {
    case "hot":
      return "wiki.mcp.live.hot";
    case "respawn":
      return "wiki.mcp.live.respawn";
    case "deferred":
      return "wiki.mcp.live.deferred";
    case "none":
      return "wiki.mcp.live.none";
    case "failed":
      return "wiki.mcp.live.failed";
    default:
      return null;
  }
}
