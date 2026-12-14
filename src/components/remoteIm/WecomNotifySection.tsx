/**
 * WeCom long-connection notification targets, event switches, and a test send.
 * Webhook mode has no proactive push, so the block stays disabled there.
 */

import { useCallback, useEffect, useState } from "react";
import { GlassModal } from "@/components/GlassModal";
import { Select } from "@/components/Select";
import { RimCheck, RimSwitch } from "@/components/remoteIm/RimControls";
import { intlLocale } from "@/i18n";
import { pickAttachFiles } from "@/lib/api/fs";
import {
  remoteImNotifyForget,
  remoteImNotifySend,
  remoteImNotifySessions,
  remoteImNotifyTest,
  type NotifySendOutcome,
  type NotifySessionRow,
} from "@/lib/remoteIm/bridgeClient";

export type NotifyEventFlags = {
  completed: boolean;
  failed: boolean;
  approval: boolean;
};

export type NotifyTargetDraft = {
  chatId: string;
  chatType: "p2p" | "group";
  alias: string;
  selected: boolean;
  senderId: string;
  lastActiveMs: number;
};

export type NotifyDraft = {
  mcpEnabled: boolean;
  events: NotifyEventFlags;
  targets: NotifyTargetDraft[];
};

type PreviewKind = "completed" | "failed" | "approval";

type Props = {
  instanceId: string;
  locale: string;
  connectMode: string;
  linked: boolean;
  saved: unknown;
  t: (key: string, vars?: Record<string, string | number>) => string;
  onChange: (draft: NotifyDraft) => void;
};

function asRecord(value: unknown): Record<string, unknown> | null {
  return value && typeof value === "object" ? (value as Record<string, unknown>) : null;
}

export function readNotifyDraft(saved: unknown): NotifyDraft {
  const notify = asRecord(asRecord(saved)?.notify);
  const events = asRecord(notify?.events);
  const targets = Array.isArray(notify?.targets) ? notify.targets : [];
  return {
    mcpEnabled: notify?.mcpEnabled === true,
    events: {
      completed: events?.completed === true,
      failed: events?.failed !== false,
      approval: events?.approval !== false,
    },
    targets: targets
      .map((row) => {
        const item = asRecord(row);
        const chatId = String(item?.chatId ?? "").trim();
        if (!chatId) return null;
        const chatType = item?.chatType === "group" ? "group" : "p2p";
        return {
          chatId,
          chatType,
          alias: String(item?.alias ?? ""),
          selected: item?.selected === true,
          senderId: "",
          lastActiveMs: 0,
        } satisfies NotifyTargetDraft;
      })
      .filter((row): row is NotifyTargetDraft => row != null),
  };
}

function mergeRows(base: NotifyTargetDraft[], live: NotifySessionRow[]): NotifyTargetDraft[] {
  const byId = new Map(base.map((row) => [row.chatId, row]));
  const next: NotifyTargetDraft[] = [];
  for (const row of live) {
    const prev = byId.get(row.chatId);
    next.push({
      chatId: row.chatId,
      chatType: row.chatType === "group" ? "group" : "p2p",
      alias: prev?.alias || row.alias || "",
      selected: prev?.selected ?? row.selected,
      senderId: row.senderId || "",
      lastActiveMs: row.lastActiveMs || 0,
    });
    byId.delete(row.chatId);
  }
  for (const row of byId.values()) next.push(row);
  return next;
}

function maskId(id: string): string {
  if (id.length <= 6) return id;
  return `${id.slice(0, 2)}…${id.slice(-2)}`;
}

function fileBase(path: string): string {
  const parts = path.split(/[/\\]/);
  return parts[parts.length - 1] || path;
}

type ComposeDraft = { text: string; files: string[] };

export function WecomNotifySection({
  instanceId,
  locale,
  connectMode,
  linked,
  saved,
  t,
  onChange,
}: Props) {
  const websocket = connectMode !== "webhook";
  const editable = websocket && linked;
  const [draft, setDraft] = useState<NotifyDraft>(() => readNotifyDraft(saved));
  const [manualOpen, setManualOpen] = useState(false);
  const [manualId, setManualId] = useState("");
  const [manualType, setManualType] = useState<"p2p" | "group">("p2p");
  const [manualAlias, setManualAlias] = useState("");
  const [preview, setPreview] = useState<PreviewKind | null>(null);
  const [removeId, setRemoveId] = useState<string | null>(null);
  const [testing, setTesting] = useState(false);
  const [results, setResults] = useState<NotifySendOutcome[] | null>(null);
  const [testError, setTestError] = useState<string | null>(null);
  const [compose, setCompose] = useState<Record<string, ComposeDraft>>({});
  const [sendingId, setSendingId] = useState<string | null>(null);
  const [composeStatus, setComposeStatus] = useState<Record<string, NotifySendOutcome>>({});

  const commit = useCallback(
    (next: NotifyDraft) => {
      setDraft(next);
      onChange(next);
    },
    [onChange],
  );

  useEffect(() => {
    let cancelled = false;
    const initial = readNotifyDraft(saved);
    setDraft(initial);
    onChange(initial);
    void remoteImNotifySessions(instanceId).then((rows) => {
      if (cancelled || !rows) return;
      setDraft((prev) => {
        const merged = { ...prev, targets: mergeRows(prev.targets, rows) };
        onChange(merged);
        return merged;
      });
    });
    return () => {
      cancelled = true;
    };
    // Reload when the saved instance changes, not on every keystroke.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [instanceId, saved]);

  const patchTarget = (chatId: string, patch: Partial<NotifyTargetDraft>) => {
    commit({
      ...draft,
      targets: draft.targets.map((row) =>
        row.chatId === chatId ? { ...row, ...patch } : row,
      ),
    });
  };

  const addManual = () => {
    const chatId = manualId.trim();
    if (!chatId) return;
    const row: NotifyTargetDraft = {
      chatId,
      chatType: manualType,
      alias: manualAlias.trim(),
      selected: true,
      senderId: "",
      lastActiveMs: 0,
    };
    const rest = draft.targets.filter((item) => item.chatId !== chatId);
    commit({ ...draft, targets: [...rest, row] });
    setManualId("");
    setManualAlias("");
    setManualOpen(false);
  };

  const confirmRemove = () => {
    if (!removeId) return;
    const chatId = removeId;
    setRemoveId(null);
    commit({
      ...draft,
      targets: draft.targets.filter((row) => row.chatId !== chatId),
    });
    void remoteImNotifyForget(instanceId, chatId);
  };

  const sendTest = async () => {
    const selected = draft.targets.filter((row) => row.selected);
    if (!selected.length || !editable) return;
    setTesting(true);
    setTestError(null);
    setResults(null);
    try {
      const rows = await remoteImNotifyTest(
        instanceId,
        selected.map((row) => ({
          chatId: row.chatId,
          chatType: row.chatType,
          alias: row.alias,
          selected: true,
        })),
      );
      setResults(rows);
    } catch (err) {
      setTestError(err instanceof Error ? err.message : String(err));
    } finally {
      setTesting(false);
    }
  };

  const composeOf = (chatId: string): ComposeDraft =>
    compose[chatId] ?? { text: "", files: [] };

  const patchCompose = (chatId: string, patch: Partial<ComposeDraft>) => {
    setCompose((prev) => {
      const current = prev[chatId] ?? { text: "", files: [] };
      return { ...prev, [chatId]: { ...current, ...patch } };
    });
  };

  const attachFiles = async (chatId: string) => {
    const picked = await pickAttachFiles();
    if (!picked?.length) return;
    const current = composeOf(chatId);
    const next = [...current.files];
    for (const path of picked) {
      if (!next.includes(path)) next.push(path);
    }
    patchCompose(chatId, { files: next.slice(0, 5) });
  };

  const sendCompose = async (row: NotifyTargetDraft) => {
    const current = composeOf(row.chatId);
    const text = current.text.trim();
    if ((!text && current.files.length === 0) || !editable || sendingId) return;
    setSendingId(row.chatId);
    setComposeStatus((prev) => {
      const next = { ...prev };
      delete next[row.chatId];
      return next;
    });
    try {
      const outcome = await remoteImNotifySend(
        instanceId,
        row.chatId,
        row.chatType,
        text,
        current.files,
      );
      setComposeStatus((prev) => ({ ...prev, [row.chatId]: outcome }));
      if (outcome.ok) patchCompose(row.chatId, { text: "", files: [] });
    } catch (err) {
      setComposeStatus((prev) => ({
        ...prev,
        [row.chatId]: {
          chatId: row.chatId,
          ok: false,
          reach: false,
          error: err instanceof Error ? err.message : String(err),
        },
      }));
    } finally {
      setSendingId(null);
    }
  };

  const formatActive = (ms: number) => {
    if (!ms) return "";
    return new Date(ms).toLocaleString(intlLocale(locale), {
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    });
  };

  return (
    <>
      <h3 className="settings-page__h2">{t("settings.remoteIm.notify")}</h3>
      <div className="settings-card" aria-disabled={!editable}>
        <p className="settings-row__desc">{t("settings.remoteIm.notify.desc")}</p>
        {!websocket ? (
          <div className="rim-callout rim-callout--warn">
            <p>{t("settings.remoteIm.notify.webhookOnly")}</p>
          </div>
        ) : null}
        {websocket && !linked ? (
          <div className="rim-callout">
            <p>{t("settings.remoteIm.notify.needConnect")}</p>
          </div>
        ) : null}

        <div className="settings-row settings-row--stack">
          <div className="settings-row__label">{t("settings.remoteIm.notify.targets")}</div>
          {draft.targets.length === 0 ? (
            <p className="settings-row__hint">{t("settings.remoteIm.notify.empty")}</p>
          ) : (
            <ul className="rim-help-list">
              {draft.targets.map((row) => (
                <li key={row.chatId}>
                  <label className="settings-row">
                    <RimCheck
                      checked={row.selected}
                      disabled={!editable}
                      ariaLabel={row.alias || row.chatId}
                      onChange={(selected) => patchTarget(row.chatId, { selected })}
                    />
                    <span>
                      {row.chatType === "group"
                        ? t("settings.remoteIm.notify.type.group")
                        : t("settings.remoteIm.notify.type.p2p")}
                      {" · "}
                      <code>{maskId(row.chatId)}</code>
                      {formatActive(row.lastActiveMs)
                        ? ` · ${formatActive(row.lastActiveMs)}`
                        : ""}
                    </span>
                  </label>
                  <input
                    className="settings-input"
                    value={row.alias}
                    disabled={!editable}
                    placeholder={t("settings.remoteIm.notify.aliasPlaceholder")}
                    aria-label={t("settings.remoteIm.notify.alias")}
                    onChange={(e) => patchTarget(row.chatId, { alias: e.target.value })}
                  />
                  <button
                    type="button"
                    className="btn btn--ghost btn--sm"
                    disabled={!editable}
                    onClick={() => {
                      void navigator.clipboard?.writeText(row.chatId);
                    }}
                  >
                    {t("settings.remoteIm.notify.copyId")}
                  </button>
                  <button
                    type="button"
                    className="btn btn--ghost btn--sm"
                    disabled={!editable}
                    onClick={() => setRemoveId(row.chatId)}
                  >
                    {t("settings.remoteIm.notify.remove")}
                  </button>
                  <div className="rim-compose">
                    <textarea
                      className="settings-input rim-compose__input"
                      value={composeOf(row.chatId).text}
                      disabled={!editable || sendingId === row.chatId}
                      placeholder={t("settings.remoteIm.notify.composePlaceholder")}
                      aria-label={t("settings.remoteIm.notify.composePlaceholder")}
                      rows={3}
                      onChange={(e) => patchCompose(row.chatId, { text: e.target.value })}
                      onKeyDown={(e) => {
                        if (e.key === "Enter" && !e.shiftKey) {
                          e.preventDefault();
                          void sendCompose(row);
                        }
                      }}
                    />
                    {composeOf(row.chatId).files.length > 0 ? (
                      <ul className="rim-compose__files">
                        {composeOf(row.chatId).files.map((path) => (
                          <li key={path}>
                            <span>{fileBase(path)}</span>
                            <button
                              type="button"
                              className="btn btn--ghost btn--sm"
                              disabled={!editable || sendingId === row.chatId}
                              onClick={() =>
                                patchCompose(row.chatId, {
                                  files: composeOf(row.chatId).files.filter((item) => item !== path),
                                })
                              }
                            >
                              {t("settings.remoteIm.notify.removeFile")}
                            </button>
                          </li>
                        ))}
                      </ul>
                    ) : null}
                    <p className="settings-row__hint">{t("settings.remoteIm.notify.composeHint")}</p>
                    <div className="rim-btn-row">
                      <button
                        type="button"
                        className="btn btn--ghost btn--sm"
                        disabled={!editable || sendingId === row.chatId}
                        onClick={() => void attachFiles(row.chatId)}
                      >
                        {t("settings.remoteIm.notify.attach")}
                      </button>
                      <button
                        type="button"
                        className="btn btn--primary btn--sm"
                        disabled={
                          !editable ||
                          sendingId != null ||
                          (!composeOf(row.chatId).text.trim() &&
                            composeOf(row.chatId).files.length === 0)
                        }
                        onClick={() => void sendCompose(row)}
                      >
                        {sendingId === row.chatId
                          ? t("settings.remoteIm.notify.sending")
                          : t("settings.remoteIm.notify.send")}
                      </button>
                    </div>
                    {composeStatus[row.chatId] ? (
                      <p
                        className="settings-row__hint"
                        role={composeStatus[row.chatId].ok ? "status" : "alert"}
                      >
                        {composeStatus[row.chatId].ok
                          ? t("settings.remoteIm.notify.testOk")
                          : composeStatus[row.chatId].reach
                            ? t("settings.remoteIm.notify.testReach")
                            : t("settings.remoteIm.notify.testFail", {
                                error: composeStatus[row.chatId].error || "",
                              })}
                      </p>
                    ) : null}
                  </div>
                </li>
              ))}
            </ul>
          )}
          <button
            type="button"
            className="btn btn--ghost btn--sm"
            disabled={!editable}
            onClick={() => setManualOpen((open) => !open)}
          >
            {t("settings.remoteIm.notify.manual")}
          </button>
          {manualOpen ? (
            <div className="settings-row settings-row--stack">
              <input
                className="settings-input"
                value={manualId}
                placeholder={t("settings.remoteIm.notify.chatId")}
                aria-label={t("settings.remoteIm.notify.chatId")}
                onChange={(e) => setManualId(e.target.value)}
              />
              <Select
                className="rim-select"
                value={manualType}
                aria-label={t("settings.remoteIm.notify.targets")}
                onChange={(value) => setManualType(value === "group" ? "group" : "p2p")}
                options={[
                  { value: "p2p", label: t("settings.remoteIm.notify.type.p2p") },
                  { value: "group", label: t("settings.remoteIm.notify.type.group") },
                ]}
              />
              <input
                className="settings-input"
                value={manualAlias}
                placeholder={t("settings.remoteIm.notify.aliasPlaceholder")}
                aria-label={t("settings.remoteIm.notify.alias")}
                onChange={(e) => setManualAlias(e.target.value)}
              />
              <button type="button" className="btn btn--ghost btn--sm" onClick={addManual}>
                {t("settings.remoteIm.notify.add")}
              </button>
            </div>
          ) : null}
        </div>

        {(
          [
            ["completed", "settings.remoteIm.notify.event.completed", "settings.remoteIm.notify.event.completedDesc"],
            ["failed", "settings.remoteIm.notify.event.failed", "settings.remoteIm.notify.event.failedDesc"],
            ["approval", "settings.remoteIm.notify.event.approval", "settings.remoteIm.notify.event.approvalDesc"],
          ] as const
        ).map(([kind, labelKey, descKey]) => (
          <div key={kind} className="settings-row">
            <div className="settings-row__text">
              <div className="settings-row__label">{t(labelKey)}</div>
              <div className="settings-row__desc">{t(descKey)}</div>
            </div>
            <button
              type="button"
              className="btn btn--ghost btn--sm"
              onClick={() => setPreview(kind)}
            >
              {t("settings.remoteIm.notify.preview")}
            </button>
            <RimSwitch
              checked={draft.events[kind]}
              disabled={!editable}
              label={t(labelKey)}
              onChange={(next) =>
                commit({ ...draft, events: { ...draft.events, [kind]: next } })
              }
            />
          </div>
        ))}

        <div className="settings-row">
          <div className="settings-row__text">
            <div className="settings-row__label">{t("settings.remoteIm.notify.mcp")}</div>
            <div className="settings-row__desc">{t("settings.remoteIm.notify.mcpDesc")}</div>
          </div>
          <RimSwitch
            checked={draft.mcpEnabled}
            disabled={!editable}
            label={t("settings.remoteIm.notify.mcp")}
            onChange={(mcpEnabled) => commit({ ...draft, mcpEnabled })}
          />
        </div>

        <div className="rim-btn-row">
          <button
            type="button"
            className="btn btn--ghost btn--sm"
            disabled={!editable || testing || !draft.targets.some((row) => row.selected)}
            onClick={() => void sendTest()}
          >
            {t("settings.remoteIm.notify.test")}
          </button>
        </div>
        {testError ? (
          <p className="settings-row__hint" role="alert">
            {t("settings.remoteIm.notify.testFail", { error: testError })}
          </p>
        ) : null}
        {results?.map((row) => (
          <p key={row.chatId} className="settings-row__hint" role="status">
            <code>{maskId(row.chatId)}</code>
            {" · "}
            {row.ok
              ? t("settings.remoteIm.notify.testOk")
              : row.reach
                ? t("settings.remoteIm.notify.testReach")
                : t("settings.remoteIm.notify.testFail", {
                    error: row.error || "",
                  })}
          </p>
        ))}
      </div>

      <GlassModal
        open={preview != null}
        onClose={() => setPreview(null)}
        title={t("settings.remoteIm.notify.previewTitle")}
        size="sm"
        closeLabel={t("common.close")}
      >
        <p className="settings-row__desc" style={{ margin: 0, whiteSpace: "pre-wrap" }}>
          {preview
            ? t(
                preview === "completed"
                  ? "settings.remoteIm.notify.sample.completed"
                  : preview === "failed"
                    ? "settings.remoteIm.notify.sample.failed"
                    : "settings.remoteIm.notify.sample.approval",
              )
            : ""}
        </p>
      </GlassModal>

      <GlassModal
        open={removeId != null}
        onClose={() => setRemoveId(null)}
        title={t("settings.remoteIm.notify.removeTitle")}
        size="sm"
        closeLabel={t("common.close")}
        footer={
          <>
            <button type="button" className="btn btn--ghost" onClick={() => setRemoveId(null)}>
              {t("settings.remoteIm.cancel")}
            </button>
            <button type="button" className="btn btn--danger" onClick={confirmRemove}>
              {t("settings.remoteIm.notify.removeConfirm")}
            </button>
          </>
        }
      >
        <p className="settings-row__desc" style={{ margin: 0 }}>
          {t("settings.remoteIm.notify.removeBody")}
        </p>
      </GlassModal>
    </>
  );
}
