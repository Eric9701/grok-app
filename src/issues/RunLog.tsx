import type { MessageKey } from "@/i18n";
import type { IssueRunLogStep } from "@/lib/api/issueBoard";

export function RunLog({
  steps,
  tr,
}: {
  steps: IssueRunLogStep[];
  tr: (key: MessageKey) => string;
}) {
  if (steps.length === 0) {
    return <p className="issue-board__empty">{tr("issueBoard.logEmpty")}</p>;
  }
  return (
    <ol className="issue-board__log" aria-label={tr("issueBoard.viewLog")}>
      {steps.map((step, index) => {
        const title = step.title === "permission" ? tr("issueBoard.log.permission") : step.title;
        const status = step.status === "allowed" ? tr("issueBoard.log.allowed") : step.status;
        const head = [kindLabel(tr, step.kind), title, status].filter(Boolean).join(" · ");
        const body = step.kind === "stderr" ? reasonOrRaw(tr, step.text) : step.text;
        return (
          <li key={`${step.kind}-${index}`} data-kind={step.kind}>
            <span className="issue-board__log-kind">{head}</span>
            {body ? <p>{body}</p> : null}
          </li>
        );
      })}
    </ol>
  );
}

function kindLabel(tr: (key: MessageKey) => string, kind: string) {
  const key = `issueBoard.log.${kind}` as MessageKey;
  const label = tr(key);
  return label === key ? kind : label;
}

function reasonOrRaw(tr: (key: MessageKey) => string, text: string) {
  const key = `issueBoard.reason.${text}` as MessageKey;
  const label = tr(key);
  return label === key ? text : label;
}
