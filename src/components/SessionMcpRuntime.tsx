import { useCallback, useEffect, useRef, useState } from "react";
import { createT, intlLocale, type Locale, type MessageKey } from "@/i18n";
import { sessionMcpRuntime, type SessionMcpServer } from "@/lib/api/runtime";
import { IconRefresh } from "@/components/icons";

const states = {
  running: ["ok", "ext.mcp.runtime.running"],
  deferred: ["muted", "ext.mcp.runtime.deferred"],
  starting: ["warn", "ext.mcp.runtime.starting"],
  failed: ["fail", "ext.mcp.status.error"],
  spawnFailed: ["fail", "ext.mcp.runtime.spawnFailed"],
  handshakeFailed: ["fail", "ext.mcp.runtime.handshakeFailed"],
  closed: ["fail", "ext.mcp.runtime.closed"],
  timeout: ["fail", "ext.market.err.timeout"],
  auth: ["auth", "ext.mcp.status.authRequired"],
} satisfies Record<SessionMcpServer["state"], [string, MessageKey]>;

export function SessionMcpRuntime({
  locale, rerunning,
}: { locale: Locale; rerunning: boolean }) {
  const tr = createT(locale);
  const [rows, setRows] = useState<SessionMcpServer[] | null>(null);
  const [busy, setBusy] = useState(true);
  const [failed, setFailed] = useState(false);
  const request = useRef(0);
  const refresh = useCallback(async () => {
    const id = ++request.current;
    setBusy(true);
    try {
      const next = await sessionMcpRuntime();
      if (id !== request.current) return;
      // Show active and failed connections before idle catalog entries.
      setRows(next && [...next].sort((a, b) =>
        Number(a.state === "deferred") - Number(b.state === "deferred")
      ));
      setFailed(false);
    } catch {
      if (id !== request.current) return;
      setRows(null);
      setFailed(true);
    } finally {
      if (id === request.current) setBusy(false);
    }
  }, []);

  const previous = useRef<boolean | undefined>(undefined);
  useEffect(() => {
    if (previous.current === undefined || (rerunning && !previous.current)) void refresh();
    previous.current = rerunning;
  }, [refresh, rerunning]);

  useEffect(() => {
    const timer = window.setInterval(() => {
      if (!document.hidden) void refresh();
    }, 15000);
    return () => {
      window.clearInterval(timer);
      request.current++;
      previous.current = undefined;
    };
  }, [refresh]);

  return (
    <section className="ext-runtime" aria-busy={busy}>
      <div className="ext-runtime__head">
        <h3 className="ext-runtime__title">
          {tr("ext.mcp.runtime.session")}{rows && ` · ${rows.length}`}
        </h3>
        <button type="button" className="btn btn--ghost" onClick={refresh} disabled={busy}
          aria-label={tr("ext.refresh")} title={tr("ext.refresh")}>
          <IconRefresh size={14} />
        </button>
      </div>
      {rows?.length ? (
        <ul className="ext-runtime__list">
          {rows.map((row) => {
            const [tone, key] = Object.hasOwn(states, row.state)
              ? states[row.state] : ["muted", "ext.mcp.status.unknown"] as const;
            return (
              <li key={row.name} className="ext-runtime__row">
                <div className="ext-runtime__head">
                  <strong>{row.name}</strong>
                  <span className={`ext-mcp-status ext-mcp-status--${tone}`}>
                    <span className="ext-mcp-status__lamp" aria-hidden />
                    <span className={`ext-badge ext-badge--${tone}`}>{tr(key)}</span>
                  </span>
                </div>
                <div className="ext-runtime__details">
                  <span>{tr("ext.mcp.runtime.counts", { tools: row.toolCount, calls: row.calls })}</span>
                  {row.pid != null && <span>PID {row.pid}</span>}
                  {row.startupMs != null && <span>{tr("ext.mcp.runtime.startup", { ms: row.startupMs })}</span>}
                  {row.lastCallMs != null && (
                    <time dateTime={new Date(row.lastCallMs).toISOString()}
                      title={new Date(row.lastCallMs).toLocaleString(intlLocale(locale))}>
                      {tr("ext.mcp.runtime.last", {
                        time: new Date(row.lastCallMs).toLocaleTimeString(intlLocale(locale)),
                      })}
                    </time>
                  )}
                  {row.lastCallFailed && (
                    <span className="ext-badge ext-badge--fail">{tr("ext.mcp.runtime.callFailed")}</span>
                  )}
                </div>
              </li>
            );
          })}
        </ul>
      ) : (
        <p className="ext-doctor__summary" role="status">
          {tr(busy ? "ext.refreshing" : failed ? "ext.mcp.runtime.unavailable"
            : rows ? "ext.mcp.doctorEmpty" : "ext.mcp.runtime.inactive")}
        </p>
      )}
    </section>
  );
}
