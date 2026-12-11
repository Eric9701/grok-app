/**
 * Settings → 知识库配置. Read-only MCP status and client snippets.
 */
import { useCallback, useEffect, useState } from "react";
import { SegmentedControl } from "@/components/ui/SegmentedControl";
import * as api from "@/lib/api";
import type { WikiMcpConfig, WikiMcpStatus } from "@/lib/api/wiki";
import { wikiMcpLiveKey, wikiMcpStatusKey } from "@/lib/wikiMcp";
import { useSettingsModel } from "@/providers/SettingsModelContext";

type McpClient = "cursor" | "codex" | "claude";

const MCP_CLIENTS: readonly McpClient[] = ["cursor", "codex", "claude"];

const MCP_SERVER_NAME: Record<McpClient, string> = {
  cursor: "atlas-wiki-cursor",
  codex: "atlas-wiki-codex",
  claude: "atlas-wiki-claude",
};

export function WikiMcpFields() {
  const { t, rowHighlight } = useSettingsModel();
  const [mcp, setMcp] = useState<WikiMcpConfig | null>(null);
  const [mcpStatus, setMcpStatus] = useState<WikiMcpStatus | null>(null);
  const [mcpBusy, setMcpBusy] = useState(false);
  const [copied, setCopied] = useState("");
  const [client, setClient] = useState<McpClient>("cursor");
  const [error, setError] = useState("");

  const reload = useCallback(async () => {
    if (!api.isTauri()) return;
    const [config, status] = await Promise.all([api.wikiMcpConfig(), api.wikiMcpStatus()]);
    setMcp(config);
    setMcpStatus(status);
  }, []);

  useEffect(() => {
    if (!api.isTauri()) return;
    void reload().catch((err) => {
      setError(err instanceof Error ? err.message : t("wiki.mcp.code.handshake_failed"));
    });
  }, [reload, t]);

  const restart = async () => {
    if (!api.isTauri() || mcpBusy) return;
    setMcpBusy(true);
    setError("");
    try {
      setMcpStatus(await api.wikiMcpRestart());
    } catch (err) {
      setError(err instanceof Error ? err.message : t("wiki.mcp.code.handshake_failed"));
    } finally {
      setMcpBusy(false);
    }
  };

  const copyText = async (text: string, which: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(which);
      window.setTimeout(() => setCopied(""), 1600);
    } catch {
      setCopied("");
    }
  };

  const tone = mcpStatus?.tone === "ok" ? "ok" : "error";
  const liveKey = mcpStatus ? wikiMcpLiveKey(mcpStatus.live) : null;
  const text = client === "cursor" ? mcp?.cursorJson || "" : client === "codex" ? mcp?.codexToml || "" : mcp?.claudeJson || "";

  return (
    <section
      className={"settings-card issue-settings__card" + rowHighlight("settings-anchor-wikiMcp")}
      id="settings-anchor-wikiMcp"
    >
      <div className="settings-row settings-row--top">
        <div className="settings-row__text">
          <div className="settings-row__label">{t("wiki.mcp")}</div>
          <div className="settings-row__desc">{t("wiki.mcpHint")}</div>
        </div>
      </div>
      <div className="issue-settings__status" aria-live="polite">
        <span className={"issue-settings__lamp issue-settings__lamp--" + tone} aria-hidden />
        <span>
          {mcpStatus ? t(wikiMcpStatusKey(mcpStatus.code)) : t("wiki.mcp.statusChecking")}
          {liveKey ? <small>{t(liveKey)}</small> : null}
        </span>
        <button
          type="button"
          className="btn btn--ghost"
          disabled={mcpBusy || !mcpStatus}
          onClick={() => void restart()}
        >
          {mcpBusy ? t("wiki.mcp.restarting") : t("wiki.mcp.restart")}
        </button>
      </div>
      {mcpStatus?.detail ? <p className="issue-settings__empty">{mcpStatus.detail}</p> : null}
      {error ? (
        <p className="settings-row__desc" role="alert">
          {error}
        </p>
      ) : null}
      <div className="issue-settings__config">
        <div className="issue-settings__config-bar">
          <SegmentedControl
            role="tablist"
            ariaLabel={t("wiki.mcp")}
            value={client}
            options={MCP_CLIENTS.map((id) => ({
              value: id,
              label: t(`wiki.mcp.client.${id}`),
            }))}
            onChange={setClient}
          />
          <button
            type="button"
            className="btn btn--ghost"
            disabled={!text}
            onClick={() => void copyText(text, client)}
          >
            {copied === client ? t("issueBoard.copied") : t("wiki.mcp.copy")}
          </button>
        </div>
        <p className="issue-settings__config-meta">
          <code>{t(`wiki.mcp.file.${client}`)}</code>
          <span>{MCP_SERVER_NAME[client]}</span>
        </p>
        <pre>{text}</pre>
      </div>
    </section>
  );
}
