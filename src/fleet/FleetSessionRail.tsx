import { useEffect, useState, useSyncExternalStore } from "react";
import { IconDeviceDesktop, IconNewChat, IconTrash } from "@/components/icons";
import { SidebarTreeReveal } from "@/components/SidebarTreeReveal";
import { Tip } from "@/components/ui/tooltip";
import { createT, type Locale } from "@/i18n";
import * as api from "@/lib/api";
import type { FleetConversation, FleetMachine } from "@/lib/api/fleet";
import { useFeatureMask } from "@/lib/featureMask";
import { FleetRemoveDialog } from "./FleetRemoveDialog";
import {
  getFleetActiveConversation,
  requestFleetConversation,
  subscribeFleetNav,
} from "./fleetSessionNav";

type Row = {
  agentId: string;
  online: boolean;
  address: string;
  conversations: FleetConversation[];
};

export function FleetSessionRail({ locale }: { locale: Locale }) {
  const tr = createT(locale);
  const { fleet } = useFeatureMask();
  const activeId = useSyncExternalStore(
    subscribeFleetNav,
    getFleetActiveConversation,
    () => null,
  );
  const [rows, setRows] = useState<Row[]>([]);
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const [removeAgentId, setRemoveAgentId] = useState<string | null>(null);

  useEffect(() => {
    if (!fleet || !api.isTauri()) {
      setRows([]);
      return;
    }
    let stop = false;
    const load = async () => {
      try {
        const [status, conversations] = await Promise.all([
          api.fleetStatus(),
          api.fleetConversations(),
        ]);
        if (stop) return;
        setRows(groupRows(status.machines, conversations));
      } catch {
        /* keep the last list */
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
  }, [fleet]);

  if (!fleet || rows.length === 0) return null;

  return (
    <div className="tree-group fleet-session-rail">
      <div className="tree-l1">{tr("fleet.sidebarSessions")}</div>
      {rows.map((row) => {
        const expanded = open[row.agentId] !== false;
        return (
          <div key={row.agentId} className="tree-project">
            <div
              className="tree-l2"
              role="button"
              tabIndex={0}
              aria-expanded={expanded}
              onClick={() =>
                setOpen((prev) => ({
                  ...prev,
                  [row.agentId]: !(prev[row.agentId] !== false),
                }))
              }
              onKeyDown={(event) => {
                if (event.key === "Enter" || event.key === " ") {
                  event.preventDefault();
                  setOpen((prev) => ({
                    ...prev,
                    [row.agentId]: !(prev[row.agentId] !== false),
                  }));
                }
              }}
            >
              <span
                className={"fleet-dot" + (row.online ? " fleet-dot--live" : "")}
                aria-hidden
              />
              <span className="tree-l2__icon" aria-hidden>
                <IconDeviceDesktop size={15} />
              </span>
              <span className="tree-l2__name">{row.agentId}</span>
              <span className="fleet-session-rail__state" title={row.address || undefined}>
                {row.address ? <span className="fleet-session-rail__ip">{row.address}</span> : null}
                {row.address ? <span aria-hidden> · </span> : null}
                {row.online ? tr("fleet.online") : tr("fleet.offline")}
              </span>
              <span className="tree-l2__actions" onClick={(event) => event.stopPropagation()}>
                {row.online ? (
                  <Tip label={tr("fleet.newConversation")}>
                    <button
                      type="button"
                      className="tree-icon-btn"
                      aria-label={tr("fleet.newConversation")}
                      onClick={() =>
                        requestFleetConversation({ kind: "new", agentId: row.agentId })
                      }
                    >
                      <IconNewChat size={14} />
                    </button>
                  </Tip>
                ) : null}
                <Tip label={tr("fleet.removeMachine", { agent: row.agentId })}>
                  <button
                    type="button"
                    className="tree-icon-btn"
                    aria-label={tr("fleet.removeMachine", { agent: row.agentId })}
                    onClick={() => setRemoveAgentId(row.agentId)}
                  >
                    <IconTrash size={14} />
                  </button>
                </Tip>
              </span>
            </div>
            <SidebarTreeReveal open={expanded}>
              {row.conversations.length === 0 ? (
                <div className="sidebar-empty fleet-session-rail__empty">
                  {row.online ? tr("fleet.sidebarEmpty") : tr("fleet.offlineHistory")}
                </div>
              ) : (
                <div className="tree-l3-list">
                  {row.conversations.map((conversation) => (
                    <button
                      key={conversation.id}
                      type="button"
                      className={
                        "tree-l3" +
                        (activeId === conversation.id ? " tree-l3--active" : "")
                      }
                      aria-current={activeId === conversation.id ? "true" : undefined}
                      title={conversation.cwd}
                      onClick={() =>
                        requestFleetConversation({ kind: "open", id: conversation.id })
                      }
                    >
                      <span className="tree-l3__title">
                        {conversationLabel(conversation)}
                      </span>
                    </button>
                  ))}
                </div>
              )}
            </SidebarTreeReveal>
          </div>
        );
      })}
      <FleetRemoveDialog
        tr={tr}
        agentId={removeAgentId}
        onClose={() => setRemoveAgentId(null)}
      />
    </div>
  );
}

export function groupRows(machines: FleetMachine[], conversations: FleetConversation[]): Row[] {
  const byAgent = new Map<string, FleetConversation[]>();
  for (const conversation of conversations) {
    const list = byAgent.get(conversation.agentId) ?? [];
    list.push(conversation);
    byAgent.set(conversation.agentId, list);
  }
  const seen = new Set<string>();
  const rows: Row[] = [];
  for (const machine of machines) {
    if (machine.local) continue;
    seen.add(machine.agentId);
    const list = byAgent.get(machine.agentId) ?? [];
    if (!machine.online && list.length === 0) continue;
    rows.push({
      agentId: machine.agentId,
      online: machine.online,
      address: machine.address?.trim() ?? "",
      conversations: [...list].sort((a, b) => b.updatedAtMs - a.updatedAtMs),
    });
  }
  for (const [agentId, list] of byAgent) {
    if (agentId === "local" || seen.has(agentId) || list.length === 0) continue;
    rows.push({
      agentId,
      online: false,
      address: "",
      conversations: [...list].sort((a, b) => b.updatedAtMs - a.updatedAtMs),
    });
  }
  rows.sort((a, b) => Number(b.online) - Number(a.online) || a.agentId.localeCompare(b.agentId));
  return rows;
}

function conversationLabel(conversation: FleetConversation) {
  const title = conversation.title.trim();
  if (title) return title;
  const parts = conversation.cwd.split(/[/\\]/).filter(Boolean);
  return parts[parts.length - 1] || conversation.id.slice(0, 8);
}
