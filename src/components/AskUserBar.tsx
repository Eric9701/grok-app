/**
 * Composer-column gate for `_x.ai/ask_user_question`.
 * Non-modal: chat stays scrollable. Collapse ≠ dismiss (#891).
 */
import { useEffect, useRef, useState } from "react";
import { AskUserForm } from "@/components/AskUserForm";
import { IconChevronUp, IconMinimize } from "@/components/icons";
import { useAskUserQuestionnaire } from "@/hooks/useAskUserQuestionnaire";
import { askUserDismissLocked } from "@/lib/askUser/askUserSettle";
import {
  askUserAnsweredCount,
  askUserBarHeading,
  askUserPendingPreview,
  fillAskUserCopy,
} from "@/lib/askUser/askUserForm";
import { shouldAskUserSubmitOnEnter } from "@/lib/askUser/askUserKeyboard";
import type { AskUserPayload } from "@/lib/session";

export type AskUserBarLabels = {
  title: string;
  submit: string;
  cancel: string;
  otherPlaceholder: string;
  freeTextHint: string;
  multiHint: string;
  minimize: string;
  restore: string;
  pendingChip: string;
  /** `{title}` `{n}` — heading when several questions share the card. */
  titleCount: string;
  /** `{answered}` `{total}` */
  progress: string;
  /** `{n}` unanswered still blocking submit. */
  remaining: string;
  questionOpen: string;
  questionDone: string;
  /** `{n}` `{preview}` for the collapsed chip. */
  pendingMany: string;
  autoCancelCountdown?: string;
};

type Props = {
  payload: AskUserPayload | null;
  labels: AskUserBarLabels;
  onSubmit: (answers: Record<string, string>) => void | Promise<void>;
  onCancel: () => void | Promise<void>;
  timeoutSec?: number;
};

function formatCountdown(template: string, seconds: number): string {
  return template.replace(/\{seconds\}/g, String(seconds));
}

export function AskUserBar({
  payload,
  labels,
  onSubmit,
  onCancel,
  timeoutSec = 0,
}: Props) {
  const {
    questions,
    open,
    selected,
    writeFreeText,
    freeText,
    busy,
    countdownSec,
    canSubmit,
    toggleOption,
    submit,
    cancel,
  } = useAskUserQuestionnaire(payload, timeoutSec, onCancel);
  const [collapsed, setCollapsed] = useState(false);
  const bodyRef = useRef<HTMLDivElement>(null);
  const answered = askUserAnsweredCount(questions, selected, freeText);
  const answeredRef = useRef(0);
  const canSubmitRef = useRef(canSubmit);
  canSubmitRef.current = canSubmit;
  const busyRef = useRef(busy);
  busyRef.current = busy;
  const submitRef = useRef<() => void>(() => {});
  submitRef.current = () => {
    void submit(onSubmit);
  };

  const scrollToFirstOpen = () => {
    const next = bodyRef.current?.querySelector<HTMLElement>(
      '.ask-user__q[data-answered="false"]',
    );
    next?.scrollIntoView?.({ block: "nearest", behavior: "smooth" });
  };

  useEffect(() => {
    setCollapsed(false);
    answeredRef.current = 0;
  }, [payload?.rpcId]);

  useEffect(() => {
    if (questions.length < 2) {
      answeredRef.current = answered;
      return;
    }
    if (answered <= answeredRef.current) {
      answeredRef.current = answered;
      return;
    }
    answeredRef.current = answered;
    scrollToFirstOpen();
  }, [answered, questions.length]);

  useEffect(() => {
    if (!open || collapsed) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setCollapsed(true);
        return;
      }
      if (
        shouldAskUserSubmitOnEnter(e) &&
        canSubmitRef.current &&
        !busyRef.current
      ) {
        e.preventDefault();
        e.stopPropagation();
        submitRef.current();
      }
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [open, collapsed]);

  if (!open || !payload) return null;

  const countdownLabel =
    countdownSec != null &&
    countdownSec > 0 &&
    labels.autoCancelCountdown
      ? formatCountdown(labels.autoCancelCountdown, countdownSec)
      : null;

  const multi = questions.length > 1;
  const heading = multi
    ? fillAskUserCopy(labels.titleCount, {
        title: labels.title,
        n: questions.length,
      })
    : askUserBarHeading(questions, labels.title);
  const hidePrompts = questions.length === 1;
  const progressLabel = multi
    ? fillAskUserCopy(labels.progress, {
        answered,
        total: questions.length,
      })
    : null;
  const remainingLabel =
    multi && !canSubmit
      ? fillAskUserCopy(labels.remaining, {
          n: questions.length - answered,
        })
      : null;
  const preview = askUserPendingPreview(questions);

  if (collapsed) {
    const collapsedLabel = multi
      ? fillAskUserCopy(labels.pendingMany, {
          n: questions.length,
          preview: preview || labels.pendingChip,
        })
      : preview || labels.pendingChip;
    return (
      <button
        type="button"
        className="ask-user-bar ask-user-bar--collapsed"
        onClick={() => setCollapsed(false)}
        aria-label={
          multi ? `${labels.pendingChip}. ${collapsedLabel}` : labels.pendingChip
        }
        title={labels.restore}
      >
        <span className="ask-user-bar__preview">{collapsedLabel}</span>
        {countdownLabel ? (
          <span className="ask-user-bar__countdown" aria-live="polite">
            {countdownLabel}
          </span>
        ) : null}
        <IconChevronUp size={14} aria-hidden />
      </button>
    );
  }

  return (
    <div
      className={"ask-user-bar" + (multi ? " ask-user-bar--multi" : "")}
      role="region"
      aria-labelledby="ask-user-bar-title"
    >
      <div className="sr-only" aria-live="assertive">
        {heading}
      </div>
      <div className="ask-user-bar__head">
        <div className="ask-user-bar__title-row">
          <h2 className="ask-user-bar__title" id="ask-user-bar-title">
            {heading}
          </h2>
          {progressLabel ? (
            <span className="ask-user-bar__badge">{progressLabel}</span>
          ) : null}
        </div>
        {countdownLabel ? (
          <span className="ask-user-bar__countdown" aria-live="polite">
            {countdownLabel}
          </span>
        ) : null}
        <button
          type="button"
          className="icon-btn ask-user-bar__minimize"
          onClick={() => setCollapsed(true)}
          aria-label={labels.minimize}
        >
          <IconMinimize size={16} />
        </button>
      </div>
      {remainingLabel ? (
        <button
          type="button"
          className="ask-user-bar__remaining"
          id="ask-user-bar-remaining"
          onClick={scrollToFirstOpen}
        >
          {remainingLabel}
        </button>
      ) : null}
      <div className="ask-user-bar__main">
        <div className="ask-user-bar__body" ref={bodyRef}>
          <AskUserForm
            questions={questions}
            selected={selected}
            freeText={freeText}
            busy={busy}
            labels={labels}
            hidePrompts={hidePrompts}
            onToggleOption={toggleOption}
            onFreeText={writeFreeText}
            onQuickPick={(key, label) => {
              void submit(onSubmit, { [key]: label });
            }}
          />
        </div>
        <div className="ask-user-bar__actions">
          <button
            type="button"
            className="btn btn--ghost"
            disabled={askUserDismissLocked(busy)}
            onClick={() => void cancel()}
          >
            {labels.cancel}
          </button>
          <button
            type="button"
            className="btn btn--solid"
            disabled={busy || !canSubmit}
            aria-describedby={
              remainingLabel ? "ask-user-bar-remaining" : undefined
            }
            onClick={() => void submit(onSubmit)}
          >
            {labels.submit}
          </button>
        </div>
      </div>
    </div>
  );
}
