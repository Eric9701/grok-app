import { useCallback, useEffect, useRef, useState } from "react";
import { createT, type Locale } from "@/i18n";
import { browserAutomationWindows, type BrowserWindowRow } from "@/lib/api/browserAutomation";
import { isTauri, listen } from "@/lib/api/host";
import { browserErrorKey } from "@/lib/browserAutomation";
import { modeKey } from "./BrowserControlBar";

type Op = "focus" | "close" | "revoke";

export function useWindowList(root: string, visible: boolean) {
  const [rows, setRows] = useState<BrowserWindowRow[]>([]);
  const [selected, select] = useState(root);
  const [error, setError] = useState("");
  const current = useRef("");
  const showControls = useRef("");
  const serial = useRef(0);
  const update = useCallback(async (tab?: string, op?: Op) => {
    const request = ++serial.current;
    try {
      const next = await browserAutomationWindows(root, tab, op);
      if (request !== serial.current) return;
      const active = next.find(row => row.active);
      const changed = current.current !== (active?.windowId ?? "");
      const show = showControls.current;
      showControls.current = "";
      current.current = active?.windowId ?? "";
      select(old => {
        if (active?.mode === "confirming") return active.tabId;
        if (show && next.some(row => row.tabId === show)) return show;
        if (active && changed) return active.tabId;
        return next.some(row => row.tabId === old) ? old : root;
      });
      setRows(prev => JSON.stringify(prev) === JSON.stringify(next) ? prev : next);
      if (op) setError("");
    } catch (e) {
      if (request === serial.current && op) setError(String(e));
    }
  }, [root]);

  useEffect(() => {
    if (!visible || !isTauri()) return;
    void update();
    let stopped = false;
    const off = listen<{ root: string; tabId: string }>("side-browser://show-controls", event => {
      if (stopped || event.root !== root) return;
      showControls.current = event.tabId;
      void update();
    });
    const timer = window.setInterval(() => void update(), 1100);
    return () => {
      stopped = true;
      void off.then(done => done()).catch(() => {});
      window.clearInterval(timer);
      serial.current++;
    };
  }, [update, visible, root]);

  return { root, rows, selected, select, update, error };
}

export function BrowserWindowStrip({locale, windows}: {
  locale: Locale | string;
  windows: ReturnType<typeof useWindowList>;
}) {
  const { root, rows, selected, select, update, error } = windows;
  if (!rows.some(r => r.tabId !== root)) return null;
  const tr = createT(locale as Locale);
  return (
    <div className="sw-windows" role="group" aria-label={tr("side.browser.windows")}>
      <div className="sw-windows__list">
        {rows.map(row => (
          <div className="sw-windows__chip" key={row.windowId} data-selected={row.tabId === selected}>
            <button type="button" aria-pressed={row.tabId === selected}
              onClick={() => select(row.tabId)}>
              {row.active && <span className="sw-windows__active">● </span>}
              {row.tabId === root ? tr("side.tab.browser") : <bdi>{row.windowId} · {row.origin}</bdi>}
              {" · "}{tr(modeKey(row.mode))}
            </button>
            <button type="button" aria-label={tr("side.browser.focusWindow")}
              title={tr("side.browser.focusWindow")} onClick={() => void update(row.tabId,"focus")}>↗</button>
            {row.tabId !== root && (
              <button type="button" aria-label={tr("common.close")}
                onClick={() => void update(row.tabId,"close")}>×</button>
            )}
          </div>
        ))}
        {rows.some(r => r.active) && <button type="button" className="chrome-btn sw-ba__btn"
          onClick={() => void update(root,"revoke")}>{tr("side.browser.revokeAll")}</button>}
      </div>
      {error && <span role="alert">{tr(browserErrorKey(error))}</span>}
    </div>
  );
}
