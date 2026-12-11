import { useState } from "react";
import * as api from "@/lib/api";
import type { MessageKey, Vars } from "@/i18n";
import { useFeatureMask } from "@/lib/featureMask";

export function ExportIssueWikiButton({
  issueId,
  tr,
}: {
  issueId: string;
  tr: (key: MessageKey, vars?: Vars) => string;
}) {
  const feature = useFeatureMask();
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const [needsOverwrite, setNeedsOverwrite] = useState(false);
  const [noLibrary, setNoLibrary] = useState(false);
  const [saved, setSaved] = useState<{ path: string; library: string } | null>(null);

  if (!feature.wiki) return null;

  const save = async (overwrite: boolean) => {
    if (!api.isTauri() || busy) return;
    setBusy(true);
    setNote("");
    setNoLibrary(false);
    try {
      const result = await api.wikiExportIssue(issueId, overwrite);
      if (result.needsOverwrite) {
        setNeedsOverwrite(true);
        setSaved(null);
        setNote(tr("wiki.exportIssueOverwrite"));
        return;
      }
      setNeedsOverwrite(false);
      setSaved({ path: result.path, library: result.library });
      setNote(result.skipped ? tr("wiki.exportIssueSkipped") : tr("wiki.exportIssueDone", { path: result.path }));
    } catch (err) {
      const text = err instanceof Error ? err.message : String(err);
      setSaved(null);
      if (text.includes("wiki_no_default")) {
        setNoLibrary(true);
        setNote(tr("wiki.exportIssueNoLibrary"));
      } else {
        setNote(tr("wiki.exportIssueFailed"));
      }
    } finally {
      setBusy(false);
    }
  };

  const compile = async () => {
    if (!saved || busy) return;
    setBusy(true);
    setNote("");
    try {
      await api.wikiIngest(saved.library, saved.path);
      setNote(tr("wiki.exportIssueCompiled"));
    } catch (err) {
      const text = err instanceof Error ? err.message : String(err);
      setNote(text.includes("wiki_ingest_busy") ? tr("wiki.errBusy") : tr("wiki.exportIssueFailed"));
    } finally {
      setBusy(false);
    }
  };

  return (
    <span className="issue-board__run-actions">
      <button
        type="button"
        className="btn btn--ghost"
        disabled={busy}
        onClick={() => void save(needsOverwrite)}
      >
        {busy
          ? tr("wiki.exportIssueBusy")
          : needsOverwrite
            ? tr("wiki.exportIssueOverwriteConfirm")
            : tr("wiki.exportIssue")}
      </button>
      {noLibrary ? (
        <button
          type="button"
          className="btn btn--ghost"
          onClick={() => {
            window.location.hash = "#/settings/wiki";
          }}
        >
          {tr("wiki.openSettings")}
        </button>
      ) : null}
      {saved ? (
        <button type="button" className="btn btn--ghost" disabled={busy} onClick={() => void compile()}>
          {tr("wiki.exportIssueCompile")}
        </button>
      ) : null}
      {note ? <span className="issue-board__comment-meta">{note}</span> : null}
    </span>
  );
}
