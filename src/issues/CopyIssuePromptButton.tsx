import { useEffect, useRef, useState } from "react";
import type { MouseEvent } from "react";
import { IconCheck, IconCopy } from "@/components/icons";
import { formatIssuePrompt, writeIssuePrompt } from "@/issues/issuePrompt";

type PromptIssue = {
  key: string;
  number: number;
  title: string;
  description: string;
};

export function CopyIssuePromptButton({
  issue,
  template,
  label,
  copiedLabel,
  failedLabel,
  variant,
  className = "",
}: {
  issue: PromptIssue;
  template: string;
  label: string;
  copiedLabel: string;
  failedLabel: string;
  variant: "icon" | "text";
  className?: string;
}) {
  const [tone, setTone] = useState<"idle" | "copied" | "failed">("idle");
  const timer = useRef(0);

  useEffect(() => () => window.clearTimeout(timer.current), []);

  const copy = async (event: MouseEvent<HTMLButtonElement>) => {
    event.stopPropagation();
    event.preventDefault();
    const ok = await writeIssuePrompt(formatIssuePrompt(issue, template));
    setTone(ok ? "copied" : "failed");
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setTone("idle"), 1600);
  };

  const live = tone === "copied" ? copiedLabel : tone === "failed" ? failedLabel : "";
  const name = tone === "copied" ? copiedLabel : tone === "failed" ? failedLabel : label;

  return (
    <button
      type="button"
      className={
        className +
        (tone === "copied" ? " is-copied" : "") +
        (tone === "failed" ? " is-failed" : "")
      }
      aria-label={name}
      title={name}
      onMouseDown={(event) => event.stopPropagation()}
      onClick={(event) => void copy(event)}
    >
      {variant === "icon" ? (
        tone === "copied" ? <IconCheck size={14} /> : <IconCopy size={14} />
      ) : (
        name
      )}
      <span className="sr-only" aria-live="polite">
        {live}
      </span>
    </button>
  );
}
