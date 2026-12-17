import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { GlassModal } from "@/components/GlassModal";
import { IconLayoutKanban } from "@tabler/icons-react";
import { IconFolder, IconFolderPlus, IconList, IconListCheck, IconPlus, IconRename, IconUser } from "@/components/icons";
import { MarkdownBody } from "@/components/MarkdownBody";
import { Select } from "@/components/Select";
import { createT, type Locale, type MessageKey } from "@/i18n";
import * as api from "@/lib/api";
import {
  ISSUE_PRIORITIES,
  ISSUE_STATUSES,
  type IssueAgent,
  type IssueCategory,
  type IssueDetail,
  type IssuePriority,
  type IssueProject,
  type IssueRunLogStep,
  type IssueStatus,
  type IssueSummary,
} from "@/lib/api/issueBoard";
import {
  CATEGORY_SWATCHES,
  categoryLabel,
  categorySwatch,
  filterIssuesByCategory,
  isBuiltinCategory,
} from "@/lib/issueBoardCategory";
import {
  consumePendingIssueFocus,
  ISSUE_FOCUS_EVENT,
  ISSUE_RUN_FINISHED_EVENT,
} from "@/issues/runNotice";
import { resolveCommentActor } from "@/issues/commentActor";
import { CommentComposer } from "@/issues/CommentComposer";
import { CopyIssuePromptButton } from "@/issues/CopyIssuePromptButton";
import { ExportIssueWikiButton } from "@/issues/ExportIssueWikiButton";
import { IssueSearchBar } from "@/issues/IssueSearchBar";
import { filterIssuesBySearch, issueSearchActive } from "@/issues/issueSearch";
import { formatListTimestamp } from "@/lib/formatDateTime";
import { RunLog } from "@/issues/RunLog";

type SidebarProject = { id: string; name: string; path: string };

export function IssuesPage({
  locale,
  sidebarProjects,
}: {
  locale: Locale;
  sidebarProjects: SidebarProject[];
}) {
  const tr = useMemo(() => createT(locale), [locale]);
  const [projects, setProjects] = useState<IssueProject[]>([]);
  const [issues, setIssues] = useState<IssueSummary[]>([]);
  const [agents, setAgents] = useState<IssueAgent[]>([]);
  const [categories, setCategories] = useState<IssueCategory[]>([]);
  const [filter, setFilter] = useState("all");
  const [categoryFilter, setCategoryFilter] = useState("all");
  const [listView, setListView] = useState(false);
  const [query, setQuery] = useState("");
  const [appliedQuery, setAppliedQuery] = useState("");
  const [statusFilter, setStatusFilter] = useState("all");
  const [priorityFilter, setPriorityFilter] = useState("all");
  const [assigneeFilter, setAssigneeFilter] = useState("all");
  const [detailId, setDetailId] = useState<string | null>(null);
  const [detail, setDetail] = useState<IssueDetail | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [projectOpen, setProjectOpen] = useState(false);
  const [editingProject, setEditingProject] = useState<IssueProject | null>(null);
  const [issueOpen, setIssueOpen] = useState(false);
  const [categoriesOpen, setCategoriesOpen] = useState(false);
  const [loaded, setLoaded] = useState(false);

  const refresh = useCallback(async () => {
    if (!api.isTauri()) {
      setLoaded(true);
      return;
    }
    try {
      const [nextProjects, nextAgents, nextCategories] = await Promise.all([
        api.issueBoardProjects(),
        api.issueBoardAgents(),
        api.issueBoardCategories(),
      ]);
      const query =
        filter === "all"
          ? {}
          : filter === "none"
            ? { unscoped: true }
            : { projectId: filter };
      const nextIssues = await api.issueBoardIssues(query);
      setProjects(nextProjects);
      setAgents(nextAgents);
      setCategories(nextCategories);
      setIssues(nextIssues);
    } catch (err) {
      setError(messageFor(tr, invokeError(err)));
    } finally {
      setLoaded(true);
    }
  }, [filter, tr]);

  useEffect(() => {
    if (!query.trim()) {
      setAppliedQuery("");
      return;
    }
    const timer = window.setTimeout(() => setAppliedQuery(query), 200);
    return () => window.clearTimeout(timer);
  }, [query]);

  useEffect(() => {
    void refresh();
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void refresh();
    }, 2000);
    return () => window.clearInterval(timer);
  }, [refresh]);

  useEffect(() => {
    const open = (id: string | null | undefined) => {
      const next = id?.trim();
      if (!next) return;
      setDetailId(next);
      if (!api.isTauri()) return;
      void api
        .issueBoardIssueGet(next)
        .then((detail) => setDetail(detail))
        .catch(() => {});
    };
    open(consumePendingIssueFocus());
    const onFocus = (ev: Event) => {
      consumePendingIssueFocus();
      open((ev as CustomEvent<{ issueId?: string }>).detail?.issueId);
    };
    window.addEventListener(ISSUE_FOCUS_EVENT, onFocus);
    return () => window.removeEventListener(ISSUE_FOCUS_EVENT, onFocus);
  }, []);

  useEffect(() => {
    if (!api.isTauri()) return;
    let stop = false;
    let unlisten = () => {};
    void api.listen(ISSUE_RUN_FINISHED_EVENT, () => {
      if (!stop) void refresh();
    }).then((fn) => {
      if (stop) fn();
      else unlisten = fn;
    });
    return () => {
      stop = true;
      unlisten();
    };
  }, [refresh]);

  useEffect(() => {
    if (!detailId || !api.isTauri()) return;
    let stop = false;
    const load = async () => {
      try {
        const next = await api.issueBoardIssueGet(detailId);
        if (!stop) setDetail(next);
      } catch (err) {
        if (!stop) setError(messageFor(tr, invokeError(err)));
      }
    };
    void load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void load();
    }, 2000);
    return () => {
      stop = true;
      window.clearInterval(timer);
    };
  }, [detailId, tr]);

  const agentName = (id: string | null | undefined) => {
    if (!id) return tr("issueBoard.unassigned");
    if (id === "human") return tr("issueBoard.human");
    return agents.find((agent) => agent.id === id)?.name || id;
  };

  const searchCriteria = useMemo(
    () => ({
      query: appliedQuery,
      status: statusFilter,
      priority: priorityFilter,
      assigneeId: assigneeFilter,
    }),
    [appliedQuery, statusFilter, priorityFilter, assigneeFilter],
  );
  const visibleIssues = useMemo(
    () => filterIssuesBySearch(filterIssuesByCategory(issues, categoryFilter), searchCriteria),
    [issues, categoryFilter, searchCriteria],
  );
  const searchNarrowed = issueSearchActive(searchCriteria) || categoryFilter !== "all";
  const canClearSearch =
    searchNarrowed || filter !== "all" || query !== appliedQuery || query.trim() !== "";
  const clearSearch = () => {
    setQuery("");
    setAppliedQuery("");
    setStatusFilter("all");
    setPriorityFilter("all");
    setAssigneeFilter("all");
    setCategoryFilter("all");
    setFilter("all");
  };

  const groups = ISSUE_STATUSES.map((status) => ({
    status,
    cards: visibleIssues.filter((issue) => issue.status === status),
  })).filter(({ cards }) => cards.length > 0);
  const projectNames = new Map(projects.map((project) => [project.id, project.name]));

  const viewTitle =
    filter === "all"
      ? tr("issueBoard.allIssues")
      : filter === "none"
        ? tr("issueBoard.unscoped")
        : projectNames.get(filter) || tr("issueBoard.projects");

  return (
    <div className="issue-board">
      {error ? <p className="issue-board__error" role="alert">{error}</p> : null}
      <div className="issue-board__split">
        <aside className="issue-board__side">
          <div className="issue-board__side-head">
            <h2>{tr("issueBoard.projects")}</h2>
            <button
              type="button"
              className="btn btn--ghost"
              onClick={() => {
                setEditingProject(null);
                setProjectOpen(true);
              }}
            >
              <IconFolderPlus size={16} /> {tr("issueBoard.newProject")}
            </button>
          </div>
          <nav className="issue-board__projects" aria-label={tr("issueBoard.projects")}>
            <button
              type="button"
              className={"issue-board__project" + (filter === "all" ? " is-active" : "")}
              aria-pressed={filter === "all"}
              onClick={() => setFilter("all")}
            >
              <span>{tr("issueBoard.allIssues")}</span>
            </button>
            <button
              type="button"
              className={"issue-board__project" + (filter === "none" ? " is-active" : "")}
              aria-pressed={filter === "none"}
              onClick={() => setFilter("none")}
            >
              <span>{tr("issueBoard.unscoped")}</span>
            </button>
            {projects.length === 0 ? (
              <p className="issue-board__empty">{tr("issueBoard.projectsEmpty")}</p>
            ) : (
              projects.map((project) => (
                <div
                  key={project.id}
                  className={"issue-board__project issue-board__project--row" + (filter === project.id ? " is-active" : "")}
                >
                  <button type="button" className="issue-board__project-pick" title={project.cwd || project.name} aria-pressed={filter === project.id} onClick={() => setFilter(project.id)}>
                    <span>{project.name}</span>
                    {project.cwd ? <small>{project.cwd}</small> : null}
                  </button>
                  <button
                    type="button"
                    className="issue-board__project-edit"
                    aria-label={tr("issueBoard.editProject")}
                    title={tr("issueBoard.editProject")}
                    onClick={() => {
                      setFilter(project.id);
                      setEditingProject(project);
                      setProjectOpen(true);
                    }}
                  >
                    <IconRename size={14} />
                  </button>
                </div>
              ))
            )}
          </nav>
        </aside>
        <section className="issue-board__work" aria-busy={!loaded}>
          <div className="issue-board__work-head">
            <div>
              <h2>
                <span title={viewTitle}>{viewTitle}</span>
                {loaded && <span className="issue-board__count" aria-live="polite">{visibleIssues.length}</span>}
              </h2>
              <p className="issue-board__note">{tr("issueBoard.hostNote")}</p>
            </div>
            <div className="issue-board__work-actions">
              <div className="issue-board__views">
                <button type="button" aria-pressed={!listView} title={tr("issueBoard.boardView")}
                  aria-label={tr("issueBoard.boardView")} onClick={() => setListView(false)}>
                  <IconLayoutKanban size={17} stroke={1.7} />
                </button>
                <button type="button" aria-pressed={listView} title={tr("issueBoard.listView")}
                  aria-label={tr("issueBoard.listView")} onClick={() => setListView(true)}>
                  <IconList size={17} />
                </button>
              </div>
              <button type="button" className="btn" onClick={() => setCategoriesOpen(true)}>
                {tr("issueBoard.manageCategories")}
              </button>
              <button type="button" className="btn btn--primary" onClick={() => setIssueOpen(true)}>
                <IconPlus size={16} /> {tr("issueBoard.newIssue")}
              </button>
            </div>
          </div>
          <IssueSearchBar
            tr={tr}
            query={query}
            onQuery={setQuery}
            status={statusFilter}
            onStatus={setStatusFilter}
            priority={priorityFilter}
            onPriority={setPriorityFilter}
            project={filter}
            onProject={setFilter}
            assignee={assigneeFilter}
            onAssignee={setAssigneeFilter}
            projects={projects}
            agents={agents}
            canClear={canClearSearch}
            onClear={clearSearch}
          />
          <div className="issue-board__filters" role="toolbar" aria-label={tr("issueBoard.category")}>
            <button
              type="button"
              className={"issue-board__filter" + (categoryFilter === "all" ? " is-active" : "")}
              aria-pressed={categoryFilter === "all"}
              onClick={() => setCategoryFilter("all")}
            >
              {tr("issueBoard.category.all")}
            </button>
            {categories.map((category) => (
              <button
                key={category.id}
                type="button"
                className={
                  "issue-board__filter issue-board__filter--" +
                  categorySwatch(categories, category.id) +
                  (categoryFilter === category.id ? " is-active" : "")
                }
                aria-pressed={categoryFilter === category.id}
                onClick={() => setCategoryFilter(category.id)}
              >
                <span
                  className={"issue-board__filter-dot issue-board__swatch--" + categorySwatch(categories, category.id)}
                  aria-hidden
                />
                <span>{categoryLabel((key) => tr(key as MessageKey), category)}</span>
              </button>
            ))}
          </div>
          {!loaded ? (
            <div className="issue-board__columns" aria-hidden>
              {ISSUE_STATUSES.slice(0, 4).map((status) => (
                <div key={status} className="issue-board__column">
                  <div className="issue-board__bone issue-board__bone--title" />
                  <div className="issue-board__bone" />
                  <div className="issue-board__bone issue-board__bone--short" />
                </div>
              ))}
            </div>
          ) : visibleIssues.length === 0 ? (
            <div className="issue-board__empty-panel" role="status">
              <IconListCheck size={32} />
              <p>{searchNarrowed ? tr("issueBoard.search.empty") : tr("issueBoard.issuesEmpty")}</p>
            </div>
          ) : (
            <div
              className={"issue-board__columns" + (listView ? " is-list" : "")}
              role="region"
              aria-label={tr(listView ? "issueBoard.listView" : "issueBoard.boardView")}
              tabIndex={0}
            >
              {groups.map(({ status, cards }) => (
                <section key={status} className={"issue-board__column issue-board__column--" + status}>
                  <h3>
                    <span>{tr(`issueBoard.status.${status}` as MessageKey)}</span>
                    <span className="issue-board__count">{cards.length}</span>
                  </h3>
                  <div className="issue-board__cards">
                    {cards.map((issue) => {
                      const project = issue.projectId ? projectNames.get(issue.projectId) : tr("issueBoard.unscoped");
                      const assignee = agentName(issue.assigneeId);
                      return (
                        <div key={issue.id} className="issue-board__card">
                          <button
                            type="button"
                            className="issue-board__card-open"
                            onClick={() => {
                              setDetailId(issue.id);
                              setDetail(null);
                            }}
                          >
                            <span className="issue-board__meta">
                              <span className="issue-board__key">{issue.key}</span>
                              <IssueLabels issue={issue} categories={categories} tr={tr} />
                            </span>
                            <span className="issue-board__title" title={issue.title}>{issue.title}</span>
                            <span className="issue-board__ownership">
                              {filter === "all" && project && (
                                <span title={project}><IconFolder size={14} /><span>{project}</span></span>
                              )}
                              <span title={assignee}><IconUser size={14} /><span>{assignee}</span></span>
                            </span>
                            {issue.latestRun && (
                              <span className="issue-board__run-state" data-state={issue.latestRun.status}>
                                {tr(`issueBoard.run.${issue.latestRun.status}` as MessageKey)}
                              </span>
                            )}
                          </button>
                          <CopyIssuePromptButton
                            issue={issue}
                            template={tr("issueBoard.copyPrompt.template")}
                            label={tr("issueBoard.copyPrompt")}
                            copiedLabel={tr("issueBoard.copied")}
                            failedLabel={tr("issueBoard.copyPrompt.failed")}
                            variant="icon"
                            className="issue-board__card-copy"
                          />
                        </div>
                      );
                    })}
                  </div>
                </section>
              ))}
            </div>
          )}
        </section>
      </div>

      <ProjectDialog
        open={projectOpen}
        project={editingProject}
        tr={tr}
        busy={busy}
        sidebarProjects={sidebarProjects}
        onClose={() => {
          setProjectOpen(false);
          setEditingProject(null);
        }}
        onSubmit={async (input) => {
          setBusy(true);
          setError("");
          try {
            if (editingProject) {
              await api.issueBoardProjectUpdate({ id: editingProject.id, ...input });
            } else {
              await api.issueBoardProjectCreate(input);
            }
            setProjectOpen(false);
            setEditingProject(null);
            await refresh();
          } catch (err) {
            setError(messageFor(tr, invokeError(err)));
          } finally {
            setBusy(false);
          }
        }}
      />
      <IssueDialog
        open={issueOpen}
        tr={tr}
        busy={busy}
        projects={projects}
        agents={agents}
        categories={categories}
        defaultProjectId={filter !== "all" && filter !== "none" ? filter : ""}
        onClose={() => setIssueOpen(false)}
        onSubmit={async (input) => {
          setBusy(true);
          setError("");
          try {
            const wrote = await api.issueBoardIssueCreate(input);
            setIssueOpen(false);
            if (wrote.reused) setError(tr("issueBoard.reused"));
            await refresh();
          } catch (err) {
            setError(messageFor(tr, invokeError(err)));
          } finally {
            setBusy(false);
          }
        }}
      />
      <CategoryManager
        open={categoriesOpen}
        tr={tr}
        busy={busy}
        categories={categories}
        onClose={() => setCategoriesOpen(false)}
        onCreate={async (name) => {
          setBusy(true);
          setError("");
          try {
            await api.issueBoardCategoryCreate({ name });
            await refresh();
            return true;
          } catch (err) {
            setError(messageFor(tr, invokeError(err)));
            return false;
          } finally {
            setBusy(false);
          }
        }}
        onUpdate={async (input) => {
          setBusy(true);
          setError("");
          try {
            await api.issueBoardCategoryUpdate(input);
            await refresh();
          } catch (err) {
            setError(messageFor(tr, invokeError(err)));
          } finally {
            setBusy(false);
          }
        }}
        onDelete={async (id) => {
          setBusy(true);
          setError("");
          try {
            await api.issueBoardCategoryDelete(id);
            if (categoryFilter === id) setCategoryFilter("all");
            await refresh();
            return true;
          } catch (err) {
            setError(messageFor(tr, invokeError(err)));
            return false;
          } finally {
            setBusy(false);
          }
        }}
      />
      <DetailDialog
        detail={detailId ? detail : null}
        locale={locale}
        tr={tr}
        projects={projects}
        agents={agents}
        categories={categories}
        busy={busy}
        onClose={() => {
          setDetailId(null);
          setDetail(null);
        }}
        onComment={async (body, assigneeId, startRun) => {
          if (!detail) return false;
          setBusy(true);
          let saved = false;
          try {
            await api.issueBoardComment({ issueId: detail.id, body, actor: "user" });
            saved = true;
            if (assigneeId) {
              const wrote = await api.issueBoardAssign({
                issueId: detail.id,
                assigneeId,
                start: startRun,
              });
              setDetail(wrote.issue);
            } else {
              setDetail(await api.issueBoardIssueGet(detail.id));
            }
            await refresh();
            return true;
          } catch (err) {
            setError(messageFor(tr, invokeError(err)));
            if (saved) {
              try {
                setDetail(await api.issueBoardIssueGet(detail.id));
                await refresh();
              } catch {
                /* the first error stays on screen */
              }
            }
            return saved;
          } finally {
            setBusy(false);
          }
        }}
        onProject={async (projectId) => {
          if (!detail) return;
          setBusy(true);
          try {
            const wrote = await api.issueBoardIssueProject({
              issueId: detail.id,
              projectId,
            });
            setDetail(wrote.issue);
            await refresh();
          } catch (err) {
            setError(messageFor(tr, invokeError(err)));
          } finally {
            setBusy(false);
          }
        }}
        onAssign={async (assigneeId, start) => {
          if (!detail) return;
          setBusy(true);
          try {
            const wrote = await api.issueBoardAssign({
              issueId: detail.id,
              assigneeId,
              start,
            });
            setDetail(wrote.issue);
            await refresh();
          } catch (err) {
            setError(messageFor(tr, invokeError(err)));
          } finally {
            setBusy(false);
          }
        }}
        onCategory={async (categoryId) => {
          if (!detail) return;
          setBusy(true);
          try {
            const wrote = await api.issueBoardIssueCategory({
              issueId: detail.id,
              categoryId,
            });
            setDetail(wrote.issue);
            await refresh();
          } catch (err) {
            setError(messageFor(tr, invokeError(err)));
          } finally {
            setBusy(false);
          }
        }}
        onStatus={async (status) => {
          if (!detail) return;
          setBusy(true);
          try {
            const wrote = await api.issueBoardStatus({
              issueId: detail.id,
              status,
              start: true,
            });
            setDetail(wrote.issue);
            await refresh();
          } catch (err) {
            setError(messageFor(tr, invokeError(err)));
          } finally {
            setBusy(false);
          }
        }}
        onCancelRun={async (id) => {
          if (!detail) return;
          setBusy(true);
          try {
            await api.issueBoardCancelRun(id);
            setDetail(await api.issueBoardIssueGet(detail.id));
            await refresh();
          } catch (err) {
            setError(messageFor(tr, invokeError(err)));
          } finally {
            setBusy(false);
          }
        }}
      />
    </div>
  );
}

function IssueLabels({
  issue,
  categories,
  tr,
}: {
  issue: IssueSummary;
  categories: IssueCategory[];
  tr: (key: MessageKey) => string;
}) {
  const category = labelForCategory(tr, categories, issue.categoryId) || tr("issueBoard.category.other");
  return (
    <>
      <span className={"issue-board__tag issue-board__tag--" + categorySwatch(categories, issue.categoryId)} title={category}>
        {category}
      </span>
      {issue.priority !== "none" && (
        <span className="issue-board__priority" data-priority={issue.priority} title={tr("issueBoard.priority")}>
          {tr(`issueBoard.priority.${issue.priority}` as MessageKey)}
        </span>
      )}
    </>
  );
}

function ProjectDialog({
  open,
  project,
  tr,
  busy,
  sidebarProjects,
  onClose,
  onSubmit,
}: {
  open: boolean;
  project: IssueProject | null;
  tr: (key: MessageKey) => string;
  busy: boolean;
  sidebarProjects: SidebarProject[];
  onClose: () => void;
  onSubmit: (input: { name: string; description: string; cwd: string }) => Promise<void>;
}) {
  const inputRef = useRef<HTMLInputElement>(null);
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [cwd, setCwd] = useState("");
  const [sidebarId, setSidebarId] = useState("");
  useEffect(() => {
    if (!open) return;
    setName(project?.name ?? "");
    setDescription(project?.description ?? "");
    setCwd(project?.cwd ?? "");
    setSidebarId("");
  }, [open, project]);
  return (
    <GlassModal
      className="issue-form-modal"
      initialFocus={() => inputRef.current}
      open={open}
      onClose={onClose}
      title={project ? tr("issueBoard.editProject") : tr("issueBoard.newProject")}
      closeLabel={tr("issueBoard.close")}
      wrapBody
      footer={
        <>
          <button type="button" className="btn" onClick={onClose}>
            {tr("issueBoard.cancel")}
          </button>
          <button
            type="button"
            className="btn btn--primary"
            disabled={busy || !name.trim()}
            onClick={() => void onSubmit({ name, description, cwd })}
          >
            {busy ? tr("issueBoard.busy") : project ? tr("issueBoard.save") : tr("issueBoard.create")}
          </button>
        </>
      }
    >
      <label className="field">
        <span>{tr("issueBoard.projectName")}</span>
        <input ref={inputRef} value={name} onChange={(event) => setName(event.target.value)} />
      </label>
      <label className="field">
        <span>{tr("issueBoard.projectDescription")}</span>
        <textarea value={description} onChange={(event) => setDescription(event.target.value)} rows={3} />
      </label>
      <label className="field">
        <span>{tr("issueBoard.useSidebarPath")}</span>
        <Select
          value={sidebarId}
          aria-label={tr("issueBoard.useSidebarPath")}
          options={[
            { value: "", label: tr("issueBoard.noSidebarProject") },
            ...sidebarProjects
              .filter((project) => project.path)
              .map((project) => ({ value: project.id, label: project.name })),
          ]}
          onChange={(id) => {
            setSidebarId(id);
            const found = sidebarProjects.find((project) => project.id === id);
            if (found) setCwd(found.path);
          }}
        />
      </label>
      <label className="field">
        <span>{tr("issueBoard.projectCwd")}</span>
        <input value={cwd} onChange={(event) => setCwd(event.target.value)} />
        <small>{tr("issueBoard.cwdHint")}</small>
      </label>
    </GlassModal>
  );
}

function IssueDialog({
  open,
  tr,
  busy,
  projects,
  agents,
  categories,
  defaultProjectId,
  onClose,
  onSubmit,
}: {
  open: boolean;
  tr: (key: MessageKey, vars?: Record<string, string | number>) => string;
  busy: boolean;
  projects: IssueProject[];
  agents: IssueAgent[];
  categories: IssueCategory[];
  defaultProjectId: string;
  onClose: () => void;
  onSubmit: (input: {
    projectId?: string | null;
    title: string;
    description: string;
    status: IssueStatus;
    priority: IssuePriority;
    categoryId?: string | null;
    assigneeId?: string | null;
    start: boolean;
  }) => Promise<void>;
}) {
  const inputRef = useRef<HTMLInputElement>(null);
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [projectId, setProjectId] = useState("");
  const [status, setStatus] = useState<IssueStatus>("todo");
  const [priority, setPriority] = useState<IssuePriority>("none");
  const [categoryId, setCategoryId] = useState("other");
  const [assigneeId, setAssigneeId] = useState("");
  const [start, setStart] = useState(true);
  useEffect(() => {
    if (!open) return;
    setTitle("");
    setDescription("");
    setProjectId(defaultProjectId);
    setStatus("todo");
    setPriority("none");
    setCategoryId("other");
    setAssigneeId("");
    setStart(true);
  }, [open, defaultProjectId]);
  return (
    <GlassModal
      className="issue-form-modal"
      initialFocus={() => inputRef.current}
      open={open}
      onClose={onClose}
      size="lg"
      title={tr("issueBoard.newIssue")}
      closeLabel={tr("issueBoard.close")}
      wrapBody
      footer={
        <>
          <button type="button" className="btn" onClick={onClose}>
            {tr("issueBoard.cancel")}
          </button>
          <button
            type="button"
            className="btn btn--primary"
            disabled={busy || !title.trim()}
            onClick={() =>
              void onSubmit({
                projectId: projectId || null,
                title,
                description,
                status,
                priority,
                categoryId,
                assigneeId: assigneeId || null,
                start,
              })
            }
          >
            {busy ? tr("issueBoard.busy") : tr("issueBoard.create")}
          </button>
        </>
      }
    >
      <label className="field">
        <span>{tr("issueBoard.issueTitle")}</span>
        <input ref={inputRef} value={title} onChange={(event) => setTitle(event.target.value)} />
      </label>
      <label className="field">
        <span>{tr("issueBoard.issueDescription")}</span>
        <textarea value={description} onChange={(event) => setDescription(event.target.value)} rows={4} />
      </label>
      <label className="field">
        <span>{tr("issueBoard.projects")}</span>
        <Select
          value={projectId}
          aria-label={tr("issueBoard.projects")}
          options={[
            { value: "", label: tr("issueBoard.unscoped") },
            ...projects.map((project) => ({ value: project.id, label: project.name })),
          ]}
          onChange={setProjectId}
        />
      </label>
      <div className="issue-board__fields">
        <label className="field">
          <span>{tr("issueBoard.status")}</span>
          <Select
            value={status}
            aria-label={tr("issueBoard.status")}
            options={ISSUE_STATUSES.map((item) => ({
              value: item,
              label: tr(`issueBoard.status.${item}` as MessageKey),
            }))}
            onChange={(value) => setStatus(value as IssueStatus)}
          />
        </label>
        <label className="field">
          <span>{tr("issueBoard.priority")}</span>
          <Select
            value={priority}
            aria-label={tr("issueBoard.priority")}
            options={ISSUE_PRIORITIES.map((item) => ({
              value: item,
              label: tr(`issueBoard.priority.${item}` as MessageKey),
            }))}
            onChange={(value) => setPriority(value as IssuePriority)}
          />
        </label>
        <label className="field">
          <span>{tr("issueBoard.category")}</span>
          <Select
            value={categoryId}
            aria-label={tr("issueBoard.category")}
            options={categoryOptions(tr, categories)}
            onChange={setCategoryId}
          />
        </label>
        <label className="field">
          <span>{tr("issueBoard.assignee")}</span>
          <Select
            value={assigneeId}
            aria-label={tr("issueBoard.assignee")}
            options={assigneeOptions(tr, agents)}
            onChange={setAssigneeId}
          />
        </label>
      </div>
      <label className="issue-board__check">
        <input type="checkbox" checked={start} onChange={(event) => setStart(event.target.checked)} />
        {tr("issueBoard.startNow")}
      </label>
    </GlassModal>
  );
}

function DetailDialog({
  detail,
  locale,
  tr,
  projects,
  agents,
  categories,
  busy,
  onClose,
  onComment,
  onProject,
  onAssign,
  onCategory,
  onStatus,
  onCancelRun,
}: {
  detail: IssueDetail | null;
  locale: Locale;
  tr: (key: MessageKey) => string;
  projects: IssueProject[];
  agents: IssueAgent[];
  categories: IssueCategory[];
  busy: boolean;
  onClose: () => void;
  onComment: (body: string, assigneeId: string | null, start: boolean) => Promise<boolean>;
  onProject: (projectId: string | null) => Promise<void>;
  onAssign: (assigneeId: string | null, start: boolean) => Promise<void>;
  onCategory: (categoryId: string) => Promise<void>;
  onStatus: (status: IssueStatus) => Promise<void>;
  onCancelRun: (id: string) => Promise<void>;
}) {
  const [start, setStart] = useState(true);
  const [showRuns, setShowRuns] = useState(false);
  const [logRunId, setLogRunId] = useState<string | null>(null);
  const [logSteps, setLogSteps] = useState<IssueRunLogStep[]>([]);
  const logLive =
    detail?.runs.some(
      (run) =>
        run.id === logRunId &&
        (run.status === "queued" || run.status === "claimed" || run.status === "running"),
    ) ?? false;
  useEffect(() => {
    setStart(true);
    setShowRuns(false);
    setLogRunId(null);
    setLogSteps([]);
  }, [detail?.id]);
  useEffect(() => {
    if (!showRuns || !logRunId || !api.isTauri()) return;
    let stop = false;
    const load = () => {
      void api
        .issueBoardRunLog(logRunId)
        .then((next) => {
          if (!stop) setLogSteps(next);
        })
        .catch(() => {});
    };
    load();
    if (!logLive) {
      return () => {
        stop = true;
      };
    }
    const timer = window.setInterval(load, 1000);
    return () => {
      stop = true;
      window.clearInterval(timer);
    };
  }, [logRunId, logLive, showRuns]);
  return (
    <GlassModal
      open={detail != null}
      onClose={onClose}
      title={detail ? `${detail.key} ${detail.title}` : tr("issueBoard.detail")}
      closeLabel={tr("issueBoard.close")}
      size="lg"
      className="issue-detail-modal"
      wrapBody
      maximizable
      maximizeLabel={tr("window.maximize")}
      restoreLabel={tr("window.restore")}
    >
      {detail ? (
        <div className="issue-board__detail">
          <div className="issue-board__detail-kind">
            <IssueLabels issue={detail} categories={categories} tr={tr} />
            <CopyIssuePromptButton
              issue={detail}
              template={tr("issueBoard.copyPrompt.template")}
              label={tr("issueBoard.copyPrompt")}
              copiedLabel={tr("issueBoard.copied")}
              failedLabel={tr("issueBoard.copyPrompt.failed")}
              variant="text"
              className="btn btn--ghost"
            />
            <ExportIssueWikiButton issueId={detail.id} tr={tr} />
          </div>
          <div className="issue-board__fields">
            <label className="field">
              <span>{tr("issueBoard.project")}</span>
              <Select
                value={detail.projectId || ""}
                aria-label={tr("issueBoard.project")}
                options={[
                  { value: "", label: tr("issueBoard.unscoped") },
                  ...projects.map((project) => ({ value: project.id, label: project.name })),
                ]}
                onChange={(value) => void onProject(value || null)}
                disabled={busy}
              />
            </label>
            <label className="field">
              <span>{tr("issueBoard.status")}</span>
              <Select
                value={detail.status}
                aria-label={tr("issueBoard.status")}
                options={ISSUE_STATUSES.map((item) => ({
                  value: item,
                  label: tr(`issueBoard.status.${item}` as MessageKey),
                }))}
                onChange={(value) => void onStatus(value as IssueStatus)}
                disabled={busy}
              />
            </label>
            <label className="field">
              <span>{tr("issueBoard.assignee")}</span>
              <Select
                value={detail.assigneeId || ""}
                aria-label={tr("issueBoard.assignee")}
                options={assigneeOptions(tr, agents)}
                onChange={(value) => void onAssign(value || null, start)}
                disabled={busy}
              />
            </label>
            <label className="field">
              <span>{tr("issueBoard.category")}</span>
              <Select
                value={detail.categoryId || "other"}
                aria-label={tr("issueBoard.category")}
                options={categoryOptions(tr, categories)}
                onChange={(value) => void onCategory(value)}
                disabled={busy}
              />
            </label>
          </div>
          <label className="issue-board__check">
            <input type="checkbox" checked={start} onChange={(event) => setStart(event.target.checked)} />
            {tr("issueBoard.startNow")}
          </label>
          {detail.description ? (
            <div className="issue-board__md">
              <MarkdownBody locale={locale}>{detail.description}</MarkdownBody>
            </div>
          ) : null}
          <div className="issue-board__activity">
            <button type="button" aria-pressed={!showRuns} onClick={() => setShowRuns(false)}>
              {tr("issueBoard.comments")} <span className="issue-board__count">{detail.comments.length}</span>
            </button>
            <button type="button" aria-pressed={showRuns} onClick={() => setShowRuns(true)}>
              {tr("issueBoard.runs")} <span className="issue-board__count">{detail.runs.length}</span>
            </button>
          </div>
          <div hidden={showRuns}>
            {detail.comments.length > 0 ? (
              <ul className="issue-board__comments">
                {detail.comments.map((comment) => {
                  const display = resolveCommentActor(comment.actor, agents, {
                    assigneeId: detail.assigneeId,
                    runs: detail.runs,
                    commentAtMs: comment.createdAtMs,
                  });
                  const who =
                    display.kind === "agent" && display.name
                      ? display.name
                      : display.kind === "human"
                        ? tr("issueBoard.human")
                        : tr(`issueBoard.actor.${display.kind}` as MessageKey);
                  const stamp = new Date(comment.createdAtMs).toISOString();
                  return (
                    <li key={comment.id} className={`issue-board__comment-card issue-board__comment-card--${display.kind}`}>
                      <header className="issue-board__comment-head">
                        <span className="issue-board__comment-who">{who}</span>
                        <time className="issue-board__comment-when" dateTime={stamp}>
                          {formatListTimestamp(stamp, locale)}
                        </time>
                      </header>
                      <div className="issue-board__md">
                        <MarkdownBody locale={locale}>{comment.body}</MarkdownBody>
                      </div>
                    </li>
                  );
                })}
              </ul>
            ) : null}
            <CommentComposer
              key={detail.id}
              tr={tr}
              agents={agents}
              busy={busy}
              start={start}
              onSubmit={onComment}
            />
          </div>
          <div hidden={!showRuns}>
            {detail.runs.length === 0 ? (
              <p className="issue-board__empty">{tr("issueBoard.noRuns")}</p>
            ) : (
              detail.runs.map((run) => {
                const open = logRunId === run.id;
                const live =
                  run.status === "queued" || run.status === "claimed" || run.status === "running";
                return (
                  <div key={run.id} className="issue-board__run-block">
                    <div className="issue-board__run">
                      <span className="issue-board__run-state" data-state={run.status}>
                        {tr(`issueBoard.run.${run.status}` as MessageKey)}
                      </span>
                      <time dateTime={new Date(run.createdAtMs).toISOString()}>
                        {formatListTimestamp(new Date(run.createdAtMs).toISOString(), locale)}
                      </time>
                      {run.failureReason ? (
                        <small>{reasonText(tr, run.failureReason)}</small>
                      ) : null}
                      <span className="issue-board__run-actions">
                        <button
                          type="button"
                          className="btn"
                          aria-expanded={open}
                          onClick={() => {
                            setLogSteps([]);
                            setLogRunId(open ? null : run.id);
                          }}
                        >
                          {open ? tr("issueBoard.hideLog") : tr("issueBoard.viewLog")}
                        </button>
                        {live ? (
                          <button
                            type="button"
                            className="btn"
                            disabled={busy}
                            onClick={() => void onCancelRun(run.id)}
                          >
                            {tr("issueBoard.cancelRun")}
                          </button>
                        ) : null}
                      </span>
                    </div>
                    {open ? <RunLog steps={logSteps} tr={tr} /> : null}
                  </div>
                );
              })
            )}
          </div>
        </div>
      ) : null}
    </GlassModal>
  );
}


function labelForCategory(
  tr: (key: MessageKey) => string,
  categories: IssueCategory[],
  categoryId: string | null | undefined,
) {
  const category = categories.find((item) => item.id === categoryId);
  if (!category) return "";
  return categoryLabel((key) => tr(key as MessageKey), category);
}

function categoryOptions(tr: (key: MessageKey) => string, categories: IssueCategory[]) {
  return categories.map((category) => ({
    value: category.id,
    label: categoryLabel((key) => tr(key as MessageKey), category),
  }));
}

function CategoryManager({
  open,
  tr,
  busy,
  categories,
  onClose,
  onCreate,
  onUpdate,
  onDelete,
}: {
  open: boolean;
  tr: (key: MessageKey) => string;
  busy: boolean;
  categories: IssueCategory[];
  onClose: () => void;
  onCreate: (name: string) => Promise<boolean>;
  onUpdate: (input: {
    id: string;
    name?: string;
    swatch?: string;
    direction?: "up" | "down";
  }) => Promise<void>;
  onDelete: (id: string) => Promise<boolean>;
}) {
  const [name, setName] = useState("");
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [pendingDelete, setPendingDelete] = useState<IssueCategory | null>(null);
  const categoriesRef = useRef(categories);
  categoriesRef.current = categories;
  useEffect(() => {
    if (!open) {
      setPendingDelete(null);
      return;
    }
    setName("");
    setDrafts(
      Object.fromEntries(categoriesRef.current.map((category) => [category.id, category.name])),
    );
    setPendingDelete(null);
  }, [open]);
  return (
    <GlassModal
      className="issue-form-modal"
      open={open}
      onClose={onClose}
      size={pendingDelete ? "md" : "lg"}
      title={pendingDelete ? tr("issueBoard.deleteCategoryTitle") : tr("issueBoard.manageCategories")}
      closeLabel={tr("issueBoard.close")}
      wrapBody
      footer={
        pendingDelete ? (
          <>
            <button type="button" className="btn" onClick={() => setPendingDelete(null)}>
              {tr("issueBoard.cancel")}
            </button>
            <button
              type="button"
              className="btn btn--primary"
              disabled={busy}
              onClick={() =>
                void onDelete(pendingDelete.id).then((ok) => {
                  if (ok) setPendingDelete(null);
                })
              }
            >
              {busy ? tr("issueBoard.busy") : tr("issueBoard.deleteCategory")}
            </button>
          </>
        ) : (
          <button type="button" className="btn" onClick={onClose}>
            {tr("issueBoard.close")}
          </button>
        )
      }
    >
      {pendingDelete ? (
        <p className="issue-board__note">{tr("issueBoard.deleteCategoryConfirm")}</p>
      ) : (
        <>
          <ul className="issue-board__categories">
            {categories.map((category, index) => {
              const builtin = isBuiltinCategory(category.id);
              const draft = drafts[category.id] ?? category.name;
              return (
                <li key={category.id} className="issue-board__category">
                  <label className="field">
                    <span className="sr-only">{tr("issueBoard.categoryName")}</span>
                    <input
                      value={draft}
                      placeholder={
                        builtin ? tr(`issueBoard.category.${category.id}` as MessageKey) : ""
                      }
                      onChange={(event) =>
                        setDrafts((current) => ({ ...current, [category.id]: event.target.value }))
                      }
                      onBlur={() => {
                        const next = draft.trim();
                        if (next === category.name.trim()) return;
                        if (!next && !builtin) {
                          setDrafts((current) => ({ ...current, [category.id]: category.name }));
                          return;
                        }
                        void onUpdate({ id: category.id, name: next });
                      }}
                    />
                  </label>
                  <div
                    className="issue-board__swatches"
                    role="group"
                    aria-label={tr("issueBoard.categorySwatch")}
                  >
                    {CATEGORY_SWATCHES.map((swatch) => (
                      <button
                        key={swatch}
                        type="button"
                        className={
                          "issue-board__swatch issue-board__swatch--" +
                          swatch +
                          (category.swatch === swatch ? " is-active" : "")
                        }
                        aria-label={tr(`issueBoard.swatch.${swatch}` as MessageKey)}
                        title={tr(`issueBoard.swatch.${swatch}` as MessageKey)}
                        aria-pressed={category.swatch === swatch}
                        disabled={busy}
                        onClick={() => {
                          if (category.swatch !== swatch) void onUpdate({ id: category.id, swatch });
                        }}
                      />
                    ))}
                  </div>
                  <div className="issue-board__category-actions">
                    <button
                      type="button"
                      className="btn"
                      disabled={busy || index === 0}
                      onClick={() => void onUpdate({ id: category.id, direction: "up" })}
                    >
                      {tr("issueBoard.moveUp")}
                    </button>
                    <button
                      type="button"
                      className="btn"
                      disabled={busy || index === categories.length - 1}
                      onClick={() => void onUpdate({ id: category.id, direction: "down" })}
                    >
                      {tr("issueBoard.moveDown")}
                    </button>
                    <button
                      type="button"
                      className="btn"
                      disabled={busy || category.id === "other"}
                      aria-label={
                        category.id === "other"
                          ? tr("issueBoard.error.category_protected")
                          : tr("issueBoard.deleteCategory")
                      }
                      onClick={() => setPendingDelete(category)}
                    >
                      {tr("issueBoard.deleteCategory")}
                    </button>
                  </div>
                </li>
              );
            })}
          </ul>
          <label className="field">
            <span>{tr("issueBoard.newCategory")}</span>
            <input value={name} onChange={(event) => setName(event.target.value)} />
          </label>
          <button
            type="button"
            className="btn btn--primary"
            disabled={busy || !name.trim()}
            onClick={() =>
              void onCreate(name.trim()).then((ok) => {
                if (ok) setName("");
              })
            }
          >
            {busy ? tr("issueBoard.busy") : tr("issueBoard.create")}
          </button>
        </>
      )}
    </GlassModal>
  );
}

function assigneeOptions(tr: (key: MessageKey) => string, agents: IssueAgent[]) {
  return [
    { value: "", label: tr("issueBoard.unassigned") },
    { value: "human", label: tr("issueBoard.human") },
    ...agents
      .filter((agent) => agent.id !== "human")
      .map((agent) => ({ value: agent.id, label: agent.name })),
  ];
}

function reasonText(tr: (key: MessageKey) => string, reason: string) {
  const key = `issueBoard.reason.${reason}` as MessageKey;
  const label = tr(key);
  return label === key ? reason : label;
}

function messageFor(tr: (key: MessageKey) => string, code: string) {
  if (!code) return tr("issueBoard.error.generic");
  if (code.includes("cwd_not_absolute")) return tr("issueBoard.error.cwd_not_absolute");
  if (code.includes("cwd_untrusted")) return tr("issueBoard.reason.cwd_untrusted");
  if (code.includes("runtime_missing")) return tr("issueBoard.reason.runtime_missing");
  if (code.includes("title_required")) return tr("issueBoard.error.title_required");
  if (code.includes("duplicate_title")) return tr("issueBoard.error.duplicate_title");
  if (code.includes("category_protected")) return tr("issueBoard.error.category_protected");
  if (code.includes("invalid_category")) return tr("issueBoard.error.invalid_category");
  if (code.includes("not_found")) return tr("issueBoard.error.not_found");
  return tr("issueBoard.error.generic");
}

function invokeError(err: unknown) {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  return "";
}

