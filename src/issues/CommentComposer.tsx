import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { MessageKey } from "@/i18n";
import type { IssueAgent } from "@/lib/api/issueBoard";
import {
  filterAgents,
  insertMention,
  mentionAtCursor,
  mentionedAgent,
  type MentionSpan,
} from "./commentMention";

type TFn = (key: MessageKey) => string;

export function CommentComposer({
  tr,
  agents,
  busy,
  start,
  onSubmit,
}: {
  tr: TFn;
  agents: IssueAgent[];
  busy: boolean;
  start: boolean;
  onSubmit: (body: string, assigneeId: string | null, start: boolean) => Promise<boolean>;
}) {
  const boxRef = useRef<HTMLTextAreaElement>(null);
  const [body, setBody] = useState("");
  const [span, setSpan] = useState<MentionSpan | null>(null);
  const [active, setActive] = useState(0);
  const [anchor, setAnchor] = useState<DOMRect | null>(null);
  const matches = span ? filterAgents(agents, span.query) : [];
  const open = span !== null;

  useEffect(() => {
    setActive(0);
  }, [span?.query]);

  useEffect(() => {
    if (!open) return;
    const place = () => {
      const box = boxRef.current;
      if (!box) return;
      setAnchor(box.getBoundingClientRect());
    };
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    return () => {
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
    };
  }, [open, body]);

  const sync = (value: string, cursor: number) => {
    setBody(value);
    setSpan(mentionAtCursor(value, cursor));
  };

  const choose = (agent: IssueAgent) => {
    if (!span) return;
    const next = insertMention(body, span, agent.name);
    setBody(next.text);
    setSpan(null);
    requestAnimationFrame(() => {
      const box = boxRef.current;
      if (!box) return;
      box.focus();
      box.setSelectionRange(next.cursor, next.cursor);
    });
  };

  const submit = () => {
    const text = body.trim();
    if (!text || busy) return;
    const agent = mentionedAgent(body, agents);
    void onSubmit(text, agent?.id ?? null, start).then((saved) => {
      if (!saved) return;
      setBody("");
      setSpan(null);
    });
  };

  return (
    <div className="issue-board__comment">
      <label className="field">
        <span>{tr("issueBoard.addComment")}</span>
        <textarea
          ref={boxRef}
          value={body}
          placeholder={tr("issueBoard.commentPlaceholder")}
          rows={3}
          aria-expanded={open}
          aria-controls={open ? "issue-mention-list" : undefined}
          onChange={(event) => sync(event.target.value, event.target.selectionStart ?? event.target.value.length)}
          onSelect={(event) => {
            const el = event.currentTarget;
            setSpan(mentionAtCursor(el.value, el.selectionStart ?? el.value.length));
          }}
          onKeyDown={(event) => {
            if (!open) return;
            if (event.key === "ArrowDown") {
              event.preventDefault();
              setActive((index) => Math.min(index + 1, Math.max(matches.length - 1, 0)));
            } else if (event.key === "ArrowUp") {
              event.preventDefault();
              setActive((index) => Math.max(index - 1, 0));
            } else if (event.key === "Escape") {
              event.preventDefault();
              setSpan(null);
            } else if (event.key === "Enter" && !event.shiftKey && matches[active]) {
              event.preventDefault();
              choose(matches[active]);
            }
          }}
        />
      </label>
      <p className="issue-board__mention-hint">{tr("issueBoard.mentionHint")}</p>
      <button type="button" className="btn btn--primary" disabled={busy || !body.trim()} onClick={submit}>
        {tr("issueBoard.addComment")}
      </button>
      {open && anchor
        ? createPortal(
            <div
              id="issue-mention-list"
              className="menu-panel composer-plus composer-plus--portal issue-board__mention"
              role="listbox"
              aria-label={tr("issueBoard.mentionLabel")}
              style={{
                left: anchor.left,
                top: anchor.top > 200 ? anchor.top - 4 : anchor.bottom + 4,
                width: Math.min(Math.max(anchor.width, 220), 420),
                transform: anchor.top > 200 ? "translateY(-100%)" : undefined,
                zIndex: 13000,
              }}
            >
              <div className="composer-plus__filter">
                <span className="composer-plus__filter-label">@</span>
                <span className={"composer-plus__filter-q" + (span.query ? "" : " composer-plus__filter-q--muted")}>
                  {span.query || tr("issueBoard.mentionLabel")}
                </span>
                <span className="composer-plus__filter-count">{matches.length}</span>
              </div>
              {matches.length === 0 ? (
                <div className="composer-plus__empty">
                  <div className="composer-plus__title">{tr("issueBoard.mentionEmpty")}</div>
                </div>
              ) : (
                <div className="composer-plus__list" role="presentation">
                  {matches.map((agent, index) => (
                    <button
                      key={agent.id}
                      type="button"
                      role="option"
                      aria-selected={index === active}
                      className={"composer-plus__item" + (index === active ? " is-active" : "")}
                      onMouseEnter={() => setActive(index)}
                      onMouseDown={(event) => event.preventDefault()}
                      onClick={() => choose(agent)}
                    >
                      <span className="composer-plus__body">
                        <span className="composer-plus__title composer-plus__title--solo" title={agent.name}>
                          <span className="composer-plus__title-text">{agent.name}</span>
                        </span>
                      </span>
                    </button>
                  ))}
                </div>
              )}
            </div>,
            document.body,
          )
        : null}
    </div>
  );
}
