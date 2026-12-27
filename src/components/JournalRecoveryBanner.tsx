import { useEffect, useState } from "react";
import type { createT } from "@/i18n";
import { listen } from "@/lib/api";
import { journalStatus, retryJournal, unsavedReply, type JournalStatus } from "@/lib/journalRecovery";

type Props = { id: string; tr: ReturnType<typeof createT> };

export function JournalRecoveryBanner({ id, tr }: Props) {
  const [issue, setIssue] = useState<JournalStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState<"failed" | "copied" | "copyFailed" | null>(null);

  useEffect(() => {
    let disposed = false;
    let version = 0;
    const update = (state: JournalStatus) => {
      if (disposed || state.sessionId !== id) return;
      version++;
      setIssue(state.dirty ? state : null);
      setFeedback(null);
    };
    const refresh = () => {
      const before = version;
      void journalStatus(id).then((state) => {
        if (before === version && state) update(state);
      });
    };
    const subscription = listen<JournalStatus>("session://journal_status", update)
      .then((off) => {
        if (!disposed) refresh();
        return off;
      }).catch(() => { refresh(); });
    window.addEventListener("focus", refresh);
    return () => {
      disposed = true;
      window.removeEventListener("focus", refresh);
      void subscription.then((off) => off?.());
    };
  }, [id]);

  if (!issue || issue.sessionId !== id) return null;
  async function run(action: "copy" | "retry") {
    setBusy(true);
    setFeedback(null);
    try {
      if (action === "copy") {
        const text = await unsavedReply(id);
        if (!text) { setFeedback("copyFailed"); return; }
        await navigator.clipboard.writeText(text);
        setFeedback("copied");
      } else {
        const status = await retryJournal(id);
        if (status.dirty) setFeedback("failed");
        else setIssue(null);
      }
    } catch {
      setFeedback(action === "copy" ? "copyFailed" : "failed");
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="view-only-banner" role="alert">
      <div className="view-only-banner__row">
        <div className="view-only-banner__copy">
          <div className="view-only-banner__title">{tr("journal.unsaved")}</div>
          <div className="view-only-banner__body">
            {tr(issue.diskFull ? "journal.diskFull" : "journal.keepOpen")}
            {feedback && <span role="status"> {tr(feedback === "copied" ? "message.copied" :
              feedback === "copyFailed" ? "smj.copyFailed" : "activity.failed")}</span>}
          </div>
        </div>
        <button type="button" className="btn btn--ghost view-only-banner__action"
          disabled={busy} onClick={() => void run("retry")}>{tr("error.action.retry")}</button>
        <button type="button" className="btn btn--ghost view-only-banner__action"
          disabled={busy} onClick={() => void run("copy")}>{tr("message.copy")}</button>
      </div>
    </div>
  );
}
