import { useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import { createT, type Locale } from "@/i18n";
import * as api from "@/lib/api";
import { showDesktopNotification } from "@/lib/desktopNotify";
import {
  ISSUE_RUN_FINISHED_EVENT,
  requestOpenIssue,
  runNoticeMessageKey,
  type IssueRunNotice,
} from "./runNotice";

type ShownNotice = IssueRunNotice & { token: string };

const NOTICE_MS = 10000;

/**
 * Toast after a task run finishes. Clicking it opens that task.
 * A desktop notification is also sent when this window is not in front.
 */
export function IssueRunNotice({ locale }: { locale: Locale }) {
  const tr = useMemo(() => createT(locale), [locale]);
  const [notices, setNotices] = useState<ShownNotice[]>([]);

  useEffect(() => {
    let stop = false;
    let unlisten = () => {};
    void api
      .listen<IssueRunNotice>(ISSUE_RUN_FINISHED_EVENT, (payload) => {
        if (stop || !payload?.issueId || !payload.key) return;
        const token = `${payload.issueId}-${Date.now()}`;
        setNotices((current) =>
          [...current, { ...payload, token }].slice(-3),
        );
        showDesktopNotification({
          title: tr(runNoticeMessageKey(payload.outcome), {
            key: payload.key,
            title: payload.title || payload.key,
          }),
          tag: `issue-run-${payload.issueId}`,
        });
        window.setTimeout(() => {
          if (stop) return;
          setNotices((current) => current.filter((item) => item.token !== token));
        }, NOTICE_MS);
      })
      .then((fn) => {
        if (stop) fn();
        else unlisten = fn;
      });
    return () => {
      stop = true;
      unlisten();
    };
  }, [tr]);

  if (notices.length === 0 || typeof document === "undefined") return null;
  return createPortal(
    <div className="issue-run-notices" aria-live="polite">
      {notices.map((notice) => (
        <button
          key={notice.token}
          type="button"
          className="app-toast"
          onClick={() => {
            requestOpenIssue(notice.issueId);
            setNotices((current) =>
              current.filter((item) => item.token !== notice.token),
            );
          }}
        >
          {tr(runNoticeMessageKey(notice.outcome), {
            key: notice.key,
            title: notice.title || notice.key,
          })}
        </button>
      ))}
    </div>,
    document.body,
  );
}
