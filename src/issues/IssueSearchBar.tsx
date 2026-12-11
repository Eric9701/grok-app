import { IconSearch } from "@/components/icons";
import { Select } from "@/components/Select";
import type { MessageKey } from "@/i18n";
import {
  ISSUE_PRIORITIES,
  ISSUE_STATUSES,
  type IssueAgent,
  type IssueProject,
} from "@/lib/api/issueBoard";

export function IssueSearchBar({
  tr,
  query,
  onQuery,
  status,
  onStatus,
  priority,
  onPriority,
  project,
  onProject,
  assignee,
  onAssignee,
  projects,
  agents,
  canClear,
  onClear,
}: {
  tr: (key: MessageKey) => string;
  query: string;
  onQuery: (value: string) => void;
  status: string;
  onStatus: (value: string) => void;
  priority: string;
  onPriority: (value: string) => void;
  project: string;
  onProject: (value: string) => void;
  assignee: string;
  onAssignee: (value: string) => void;
  projects: IssueProject[];
  agents: IssueAgent[];
  canClear: boolean;
  onClear: () => void;
}) {
  return (
    <div className="issue-board__search">
      <div className="issue-board__search-row">
        <label className="issue-board__search-field">
          <IconSearch size={14} />
          <input
            type="search"
            value={query}
            placeholder={tr("issueBoard.search.placeholder")}
            aria-label={tr("issueBoard.search")}
            autoComplete="off"
            onChange={(event) => onQuery(event.target.value)}
          />
        </label>
        {canClear ? (
          <button type="button" className="btn btn--ghost" onClick={onClear}>
            {tr("issueBoard.search.clear")}
          </button>
        ) : null}
      </div>
      <div className="issue-board__search-row">
        <Select
          value={status}
          aria-label={tr("issueBoard.status")}
          options={[
            { value: "all", label: tr("issueBoard.search.statusAll") },
            ...ISSUE_STATUSES.map((item) => ({
              value: item,
              label: tr(`issueBoard.status.${item}` as MessageKey),
            })),
          ]}
          onChange={onStatus}
        />
        <Select
          value={priority}
          aria-label={tr("issueBoard.priority")}
          options={[
            { value: "all", label: tr("issueBoard.search.priorityAll") },
            ...ISSUE_PRIORITIES.map((item) => ({
              value: item,
              label: tr(`issueBoard.priority.${item}` as MessageKey),
            })),
          ]}
          onChange={onPriority}
        />
        <Select
          value={project}
          aria-label={tr("issueBoard.project")}
          searchable={projects.length > 6}
          searchPlaceholder={tr("issueBoard.search")}
          emptyLabel={tr("issueBoard.search.empty")}
          options={[
            { value: "all", label: tr("issueBoard.search.projectAll") },
            { value: "none", label: tr("issueBoard.unscoped") },
            ...projects.map((item) => ({ value: item.id, label: item.name })),
          ]}
          onChange={onProject}
        />
        <Select
          value={assignee}
          aria-label={tr("issueBoard.assignee")}
          searchable={agents.length > 6}
          searchPlaceholder={tr("issueBoard.search")}
          emptyLabel={tr("issueBoard.search.empty")}
          options={[
            { value: "all", label: tr("issueBoard.search.assigneeAll") },
            { value: "none", label: tr("issueBoard.unassigned") },
            { value: "human", label: tr("issueBoard.human") },
            ...agents
              .filter((agent) => agent.id !== "human")
              .map((agent) => ({ value: agent.id, label: agent.name })),
          ]}
          onChange={onAssignee}
        />
      </div>
    </div>
  );
}
