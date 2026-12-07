/**
 * Settings → 任务配置. Agents and the local MCP snippet.
 */
import { useCallback, useEffect, useState } from "react";
import { Select } from "@/components/Select";
import { SegmentedControl } from "@/components/ui/SegmentedControl";
import * as api from "@/lib/api";
import type { IssueAgent, IssueMcpConfig, IssueMcpStatus } from "@/lib/api/issueBoard";
import { GROK_BUILD_MODELS } from "@/lib/grokCatalog";
import { issueMcpLiveKey, issueMcpStatusKey } from "@/lib/issueBoardMcp";
import { useSettingsModel } from "@/providers/SettingsModelContext";

type Draft = {
  id: string | null;
  name: string;
  instructions: string;
  runtimeProfileId: string;
  model: string;
};

const EMPTY_DRAFT: Draft = {
  id: null,
  name: "",
  instructions: "",
  runtimeProfileId: "",
  model: "",
};

export function IssueBoardSettings() {
  const { t, rowHighlight } = useSettingsModel();
  const [agents, setAgents] = useState<IssueAgent[]>([]);
  const [agentsReady, setAgentsReady] = useState(false);
  const [profiles, setProfiles] = useState<api.RuntimeProfile[]>([]);
  const [catalog, setCatalog] = useState<Array<{ id: string; label: string }>>([]);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [mcp, setMcp] = useState<IssueMcpConfig | null>(null);
  const [mcpStatus, setMcpStatus] = useState<IssueMcpStatus | null>(null);
  const [mcpBusy, setMcpBusy] = useState(false);
  const [copied, setCopied] = useState("");
  const [client, setClient] = useState<McpClient>("cursor");

  const reloadAgents = useCallback(async () => {
    if (!api.isTauri()) return;
    setAgents(await api.issueBoardAgents());
    setAgentsReady(true);
  }, []);

  const reloadMcp = useCallback(async () => {
    if (!api.isTauri()) return;
    const [config, status] = await Promise.all([
      api.issueBoardMcpConfig(),
      api.issueBoardMcpStatus(),
    ]);
    setMcp(config);
    setMcpStatus(status);
  }, []);

  useEffect(() => {
    if (!api.isTauri()) return;
    void reloadAgents().catch((err) => {
      setAgentsReady(true);
      setError(messageOf(err, t("issueBoard.error.generic")));
    });
    void api
      .agentRuntimesGet()
      .then((file) => setProfiles(file.profiles.filter((profile) => profile.enabled)))
      .catch(() => setProfiles([]));
    void api
      .modelsListAvailable()
      .then((result) => {
        const models = (result.models ?? [])
          .map((item) => ({
            id: item.id?.trim() || "",
            label: item.label?.trim() || item.id?.trim() || "",
          }))
          .filter((item) => item.id);
        setCatalog(
          models.length > 0
            ? models
            : GROK_BUILD_MODELS.map((item) => ({ id: item.id, label: item.label })),
        );
      })
      .catch(() => {
        setCatalog(GROK_BUILD_MODELS.map((item) => ({ id: item.id, label: item.label })));
      });
  }, [reloadAgents, t]);

  useEffect(() => {
    let stop = false;
    const load = () => {
      void reloadMcp().catch((err) => {
        if (!stop) setError(messageOf(err, t("issueBoard.mcp.code.handshake_failed")));
      });
    };
    load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") load();
    }, 4000);
    return () => {
      stop = true;
      window.clearInterval(timer);
    };
  }, [reloadMcp, t]);

  const saved = agents.filter((agent) => agent.id !== "human");
  const liveKey = mcpStatus ? issueMcpLiveKey(mcpStatus.live) : null;
  const tone = mcpStatus?.tone === "ok" ? "ok" : mcpStatus ? "error" : "pending";

  const save = async () => {
    if (!draft || busy || !draft.name.trim()) return;
    setBusy(true);
    setError("");
    try {
      const current = saved.find((agent) => agent.id === draft.id);
      await api.issueBoardAgentSave({
        id: draft.id,
        name: draft.name,
        instructions: draft.instructions,
        runtimeProfileId: draft.runtimeProfileId,
        model: draft.model,
        maxConcurrent: current?.maxConcurrent,
      });
      await reloadAgents();
      setDraft(null);
    } catch (err) {
      setError(messageOf(err, t("issueBoard.error.generic")));
    } finally {
      setBusy(false);
    }
  };

  const restart = async () => {
    if (!api.isTauri() || mcpBusy) return;
    setMcpBusy(true);
    setError("");
    try {
      setMcpStatus(await api.issueBoardMcpRestart());
    } catch (err) {
      setError(messageOf(err, t("issueBoard.mcp.code.handshake_failed")));
    } finally {
      setMcpBusy(false);
    }
  };

  return (
    <div className="issue-settings">
      {error ? (
        <p className="issue-settings__error" role="alert">
          {error}
        </p>
      ) : null}
      <section
        className={"settings-card issue-settings__card" + rowHighlight("settings-anchor-issueAgents")}
        id="settings-anchor-issueAgents"
      >
        <div className="settings-row settings-row--top">
          <div className="settings-row__text">
            <div className="settings-row__label">{t("issueBoard.agents")}</div>
            <div className="settings-row__desc">{t("issueBoard.settingsAgentsDesc")}</div>
          </div>
          <button
            type="button"
            className="btn btn--ghost"
            onClick={() => setDraft({ ...EMPTY_DRAFT })}
          >
            {t("issueBoard.newAgent")}
          </button>
        </div>
        {!agentsReady ? null : saved.length === 0 && !draft ? (
          <p className="issue-settings__empty">{t("issueBoard.agentsEmpty")}</p>
        ) : (
          <div className={"issue-settings__split" + (draft ? "" : " issue-settings__split--list")}>
            <ul className="issue-settings__list">
              {saved.map((agent) => (
                <li key={agent.id}>
                  <button
                    type="button"
                    className={
                      "issue-settings__agent" + (draft?.id === agent.id ? " is-active" : "")
                    }
                    onClick={() =>
                      setDraft({
                        id: agent.id,
                        name: agent.name,
                        instructions: agent.instructions,
                        runtimeProfileId: agent.runtimeProfileId,
                        model: agent.model || "",
                      })
                    }
                  >
                    <span>{agent.name}</span>
                    <small>
                      {runtimeLabel(agent.runtimeProfileId, profiles, t("issueBoard.runtimeDefault"))}
                      {" · "}
                      {agent.model.trim() || t("issueBoard.modelDefault")}
                    </small>
                  </button>
                </li>
              ))}
            </ul>
            {draft ? (
              <div className="issue-settings__editor">
                <label className="field">
                  <span>{t("issueBoard.agentName")}</span>
                  <input
                    value={draft.name}
                    onChange={(event) => setDraft({ ...draft, name: event.target.value })}
                  />
                </label>
                <label className="field">
                  <span>{t("issueBoard.agentInstructions")}</span>
                  <textarea
                    value={draft.instructions}
                    rows={4}
                    onChange={(event) => setDraft({ ...draft, instructions: event.target.value })}
                  />
                </label>
                <label className="field">
                  <span>{t("issueBoard.runtime")}</span>
                  <Select
                    value={draft.runtimeProfileId}
                    aria-label={t("issueBoard.runtime")}
                    options={[
                      { value: "", label: t("issueBoard.runtimeDefault") },
                      ...profiles.map((profile) => ({
                        value: profile.id,
                        label: profile.label || profile.kind,
                      })),
                    ]}
                    onChange={(runtimeProfileId) => setDraft({ ...draft, runtimeProfileId })}
                  />
                </label>
                <ModelField
                  label={t("issueBoard.model")}
                  hint={t("issueBoard.modelHint")}
                  emptyLabel={t("issueBoard.modelDefault")}
                  model={draft.model}
                  atlas={atlasRuntime(draft.runtimeProfileId, profiles)}
                  catalog={catalog}
                  onChange={(model) => setDraft({ ...draft, model })}
                />
                {profiles.length === 0 ? (
                  <p className="issue-settings__empty">{t("issueBoard.noRuntimes")}</p>
                ) : null}
                <div className="issue-settings__actions">
                  <button type="button" className="btn btn--ghost" onClick={() => setDraft(null)}>
                    {t("issueBoard.cancel")}
                  </button>
                  <button
                    type="button"
                    className="btn btn--primary"
                    disabled={busy || !draft.name.trim()}
                    onClick={() => void save()}
                  >
                    {busy ? t("issueBoard.busy") : t("issueBoard.save")}
                  </button>
                </div>
              </div>
            ) : null}
          </div>
        )}
      </section>

      <section
        className={"settings-card issue-settings__card" + rowHighlight("settings-anchor-issueMcp")}
        id="settings-anchor-issueMcp"
      >
        <div className="settings-row settings-row--top">
          <div className="settings-row__text">
            <div className="settings-row__label">{t("issueBoard.mcp")}</div>
            <div className="settings-row__desc">{t("issueBoard.mcpHint")}</div>
          </div>
        </div>
        <div className="issue-settings__status" aria-live="polite">
          <span className={"issue-settings__lamp issue-settings__lamp--" + tone} aria-hidden />
          <span>
            {mcpStatus
              ? t(issueMcpStatusKey(mcpStatus.code))
              : t("issueBoard.mcp.statusChecking")}
            {liveKey ? <small>{t(liveKey)}</small> : null}
          </span>
          <button
            type="button"
            className="btn btn--ghost"
            disabled={mcpBusy || !mcpStatus}
            onClick={() => void restart()}
          >
            {mcpBusy ? t("issueBoard.mcp.restarting") : t("issueBoard.mcp.restart")}
          </button>
        </div>
        {mcpStatus?.detail ? <p className="issue-settings__empty">{mcpStatus.detail}</p> : null}
        <McpSnippet
          client={client}
          onClient={setClient}
          copied={copied === client}
          cursorJson={mcp?.cursorJson || ""}
          codexToml={mcp?.codexToml || ""}
          claudeJson={mcp?.claudeJson || ""}
          label={(key) => t(key)}
          onCopy={(which, text) => void copyText(text, which, setCopied)}
        />
      </section>
    </div>
  );
}

type McpClient = "cursor" | "codex" | "claude";

const MCP_CLIENTS: readonly McpClient[] = ["cursor", "codex", "claude"];

const MCP_SERVER_NAME: Record<McpClient, string> = {
  cursor: "atlas-issues-cursor",
  codex: "atlas-issue-codex",
  claude: "atlas-issue-claude",
};

function McpSnippet({
  client,
  onClient,
  copied,
  cursorJson,
  codexToml,
  claudeJson,
  label,
  onCopy,
}: {
  client: McpClient;
  onClient: (client: McpClient) => void;
  copied: boolean;
  cursorJson: string;
  codexToml: string;
  claudeJson: string;
  label: (key: string) => string;
  onCopy: (which: McpClient, text: string) => void;
}) {
  const text = client === "cursor" ? cursorJson : client === "codex" ? codexToml : claudeJson;
  return (
    <div className="issue-settings__config">
      <div className="issue-settings__config-bar">
        <SegmentedControl
          role="tablist"
          ariaLabel={label("issueBoard.mcp")}
          value={client}
          options={MCP_CLIENTS.map((id) => ({
            value: id,
            label: label(`issueBoard.mcp.client.${id}`),
          }))}
          onChange={onClient}
        />
        <button
          type="button"
          className="btn btn--ghost"
          disabled={!text}
          onClick={() => onCopy(client, text)}
        >
          {copied ? label("issueBoard.copied") : label("issueBoard.mcp.copy")}
        </button>
      </div>
      <p className="issue-settings__config-meta">
        <code>{label(`issueBoard.mcp.file.${client}`)}</code>
        <span>{MCP_SERVER_NAME[client]}</span>
      </p>
      <pre>{text}</pre>
    </div>
  );
}

function ModelField({
  label,
  hint,
  emptyLabel,
  model,
  atlas,
  catalog,
  onChange,
}: {
  label: string;
  hint: string;
  emptyLabel: string;
  model: string;
  atlas: boolean;
  catalog: Array<{ id: string; label: string }>;
  onChange: (value: string) => void;
}) {
  const options = [
    { value: "", label: emptyLabel },
    ...catalog.map((item) => ({ value: item.id, label: item.label || item.id })),
  ];
  if (model && !options.some((item) => item.value === model)) {
    options.push({ value: model, label: model });
  }
  return (
    <label className="field">
      <span>{label}</span>
      {atlas ? (
        <Select value={model} aria-label={label} options={options} onChange={onChange} />
      ) : (
        <input
          value={model}
          aria-label={label}
          spellCheck={false}
          onChange={(event) => onChange(event.target.value)}
        />
      )}
      <p className="issue-settings__hint">{hint}</p>
    </label>
  );
}

function atlasRuntime(profileId: string, profiles: api.RuntimeProfile[]) {
  if (!profileId) return true;
  return profiles.find((profile) => profile.id === profileId)?.kind === "atlas";
}

function runtimeLabel(profileId: string, profiles: api.RuntimeProfile[], fallback: string) {
  if (!profileId) return fallback;
  const profile = profiles.find((item) => item.id === profileId);
  return profile?.label || profile?.kind || profileId;
}

function messageOf(err: unknown, fallback: string) {
  if (typeof err === "string" && err.trim()) return err;
  if (err instanceof Error && err.message.trim()) return err.message;
  return fallback;
}

async function copyText(text: string, which: string, setCopied: (value: string) => void) {
  if (!text) return;
  try {
    await navigator.clipboard.writeText(text);
    setCopied(which);
  } catch {
    setCopied("");
  }
}
