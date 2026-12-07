import { useEffect, useRef } from "react";
import { MarkdownBody } from "@/components/MarkdownBody";
import { ChatItem } from "@/components/lobe-chat/ChatItem";
import { IconArrowUp, IconRefresh } from "@/components/icons";
import { Select } from "@/components/Select";
import type { Locale, MessageKey } from "@/i18n";
import type {
  FleetConversationTrace,
  FleetModel,
  FleetStep,
  FleetTranscriptEntry,
} from "@/lib/api/fleet";

type TFn = (
  key: MessageKey,
  vars?: Record<string, string | number | null | undefined>,
) => string;

const REASON_KEY: Record<string, MessageKey> = {
  runtime_offline: "fleet.reason.offline",
  environment_prepare_failed: "fleet.reason.prepare",
  runtime_missing_executable: "fleet.cliMissing",
  prompt_failed: "fleet.reason.prompt",
  model_rejected: "fleet.reason.model",
  cancelled: "fleet.status.cancelled",
};

export function FleetConversation({
  tr,
  locale,
  trace,
  address,
  draftCwd,
  models,
  modelId,
  modelsBusy,
  modelsFromWorker,
  busy,
  error,
  onDraftCwd,
  onOpenCwd,
  onModelId,
  onRefreshModels,
  onPrompt,
  prompt,
  onSend,
  onClose,
  readOnly,
}: {
  tr: TFn;
  locale: Locale;
  trace: FleetConversationTrace | null;
  address?: string;
  draftCwd: string;
  models: FleetModel[];
  modelId: string;
  modelsBusy: boolean;
  modelsFromWorker: boolean;
  busy: boolean;
  error?: string;
  onDraftCwd: (value: string) => void;
  onOpenCwd: () => void;
  onModelId: (value: string) => void;
  onRefreshModels: () => void;
  onPrompt: (value: string) => void;
  prompt: string;
  onSend: () => void;
  onClose: () => void;
  readOnly?: boolean;
}) {
  const needsCwd = !trace?.id;
  const scrollRef = useRef<HTMLDivElement>(null);
  const entries = trace?.entries ?? [];
  const live = trace?.liveSteps ?? [];
  const modelOptions = models.length
    ? [
        { value: "", label: tr("fleet.modelDefault") },
        ...models.map((model) => ({
          value: model.id,
          label: modelLabel(model, models),
          keywords: `${model.name} ${model.id}`.toLowerCase(),
        })),
      ]
    : [
        {
          value: "",
          label: modelsBusy ? tr("fleet.modelRefreshing") : tr("fleet.modelEmpty"),
        },
      ];

  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
  }, [entries.length, live.length, trace?.waiting, trace?.id]);

  return (
    <section className="fleet-chat-page" aria-label={tr("fleet.conversation")}>
      <div className="fleet-chat-page__bar">
        <span className={"fleet-dot" + (trace?.online ? " fleet-dot--live" : "")} aria-hidden />
        <span className="fleet-chat-page__who">{trace?.agentId}</span>
        {address ? <span className="fleet-chat-page__ip">{address}</span> : null}
        <span>{trace?.online ? tr("fleet.online") : tr("fleet.offline")}</span>
        {trace?.cwd ? <span className="fleet-chat-page__cwd">{trace.cwd}</span> : null}
        <button type="button" className="btn btn--ghost" onClick={onClose}>
          {tr("fleet.backToTasks")}
        </button>
      </div>
      {readOnly ? null : <p className="fleet-chat-page__note">{tr("fleet.autoApprove")}</p>}
      {trace?.sessionStale && !readOnly ? (
        <p className="fleet-chat-page__note" role="status">
          {tr("fleet.sessionStale")}
        </p>
      ) : null}
      {readOnly ? (
        <p className="fleet-chat-page__note" role="status">
          {tr("fleet.offlineHistory")}
        </p>
      ) : null}
      <div className="lobe-chat">
        <div ref={scrollRef} className="lobe-chat__scroll">
          <div className="lobe-chat__inner">
            {entries.length === 0 && live.length === 0 ? (
              <div className="lobe-chat-empty">
                <p className="lobe-chat-empty__desc">{tr("fleet.conversationEmpty")}</p>
              </div>
            ) : null}
            {entries.map((entry, index) => (
              <TranscriptRow
                key={`${entry.turnId}-${entry.role}-${index}`}
                tr={tr}
                locale={locale}
                entry={entry}
              />
            ))}
            {live.map((step, index) => (
              <StepRow key={`live-${step.kind}-${index}`} locale={locale} step={step} />
            ))}
            {trace?.waiting ? (
              <p className="lobe-chat-compact" role="status">
                {tr("fleet.waiting")}
              </p>
            ) : null}
            <div className="lobe-chat__end-pad" />
          </div>
        </div>
      </div>
      {readOnly ? null : needsCwd ? (
        <div className="composer-wrap composer-wrap--float">
          <form
            className="composer"
            onSubmit={(event) => {
              event.preventDefault();
              if (!busy) onOpenCwd();
            }}
          >
            <label>
              <span className="fleet-chat-page__note">{tr("fleet.cwd")}</span>
              <input
                className="settings-input"
                value={draftCwd}
                onChange={(event) => onDraftCwd(event.target.value)}
                spellCheck={false}
                autoComplete="off"
                aria-invalid={error ? true : undefined}
              />
            </label>
            <span className="fleet-form__hint">{tr("fleet.cwdHint")}</span>
            {error ? (
              <p className="fleet-page__error" role="alert">
                {error}
              </p>
            ) : null}
            <div className="composer__row">
              <button
                type="submit"
                className="btn btn--primary"
                disabled={busy || !draftCwd.trim()}
              >
                {tr("fleet.newConversation")}
              </button>
            </div>
          </form>
        </div>
      ) : (
        <div className="composer-wrap composer-wrap--float">
          <form
            className="composer"
            onSubmit={(event) => {
              event.preventDefault();
              if (!busy && prompt.trim()) onSend();
            }}
          >
            <textarea
              className="composer__input"
              value={prompt}
              rows={2}
              placeholder={tr("composer.placeholder")}
              aria-label={tr("fleet.prompt")}
              onChange={(event) => onPrompt(event.target.value)}
              onKeyDown={(event) => {
                if (
                  event.key === "Enter" &&
                  !event.shiftKey &&
                  !event.nativeEvent.isComposing
                ) {
                  event.preventDefault();
                  if (!busy && prompt.trim()) onSend();
                }
              }}
            />
            <div className="composer__row">
              <div className="fleet-chat-page__model">
                <Select
                  value={models.some((model) => model.id === modelId) ? modelId : ""}
                  options={modelOptions}
                  onChange={onModelId}
                  disabled={modelsBusy || models.length === 0}
                  aria-label={tr("fleet.model")}
                  searchable={models.length > 8}
                  searchPlaceholder={tr("fleet.model")}
                  emptyLabel={tr("fleet.modelNoMatch")}
                />
              </div>
              <button
                type="button"
                className="icon-btn"
                disabled={modelsBusy}
                aria-label={modelsBusy ? tr("fleet.modelRefreshing") : tr("fleet.modelRefresh")}
                onClick={() => {
                  if (!modelsBusy) onRefreshModels();
                }}
              >
                <IconRefresh size={16} />
              </button>
              <button
                type="submit"
                className="icon-btn icon-btn--primary"
                disabled={busy || !prompt.trim()}
                aria-label={busy ? tr("fleet.sending") : tr("fleet.send")}
              >
                <IconArrowUp size={16} />
              </button>
            </div>
            <span className="fleet-form__hint">
              {modelsFromWorker ? tr("fleet.modelWorkerHint") : tr("fleet.modelHint")}
            </span>
            {error ? (
              <p className="fleet-page__error" role="alert">
                {error}
              </p>
            ) : null}
          </form>
        </div>
      )}
    </section>
  );
}

function TranscriptRow({
  tr,
  locale,
  entry,
}: {
  tr: TFn;
  locale: Locale;
  entry: FleetTranscriptEntry;
}) {
  if (entry.role === "user") {
    return (
      <ChatItem
        placement="right"
        showAvatar={false}
        message={
          <div className="lobe-chat-bubble">
            <span className="user-msg-body">
              <span className="user-msg-body__text">{entry.text}</span>
            </span>
          </div>
        }
      />
    );
  }
  if (entry.role === "failure") {
    const key = entry.failureReason ? REASON_KEY[entry.failureReason] : undefined;
    return (
      <p className="lobe-chat-compact" role="status">
        {key ? tr(key) : tr("fleet.reason.prompt")}
      </p>
    );
  }
  if (entry.step) return <StepRow locale={locale} step={entry.step} />;
  return null;
}

function StepRow({ locale, step }: { locale: Locale; step: FleetStep }) {
  if (step.kind === "message" && step.text) {
    return (
      <ChatItem
        placement="left"
        showAvatar={false}
        message={
          <div className="md-body">
            <MarkdownBody locale={locale}>{step.text}</MarkdownBody>
          </div>
        }
      />
    );
  }
  if (step.kind === "tool") {
    const title = step.title || step.toolName;
    if (!title && !step.text) return null;
    return (
      <div className="lobe-chat-compact" data-kind="tool">
        <div className="lobe-chat-compact__body">
          {title ? <div className="lobe-chat-compact__title">{title}</div> : null}
          {step.text ? <div className="lobe-chat-compact__detail">{step.text}</div> : null}
        </div>
      </div>
    );
  }
  if (!step.text) return null;
  return (
    <div className="lobe-chat-compact" data-kind={step.kind}>
      <div className="lobe-chat-compact__body">
        <div className="lobe-chat-compact__detail">{step.text}</div>
      </div>
    </div>
  );
}

function modelLabel(model: FleetModel, models: FleetModel[]) {
  const name = model.name.trim() || model.id;
  const same = models.filter((item) => (item.name.trim() || item.id) === name).length;
  return same > 1 && name !== model.id ? `${name} · ${model.id}` : name;
}
