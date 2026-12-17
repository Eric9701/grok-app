import { useEffect, useState } from "react";
import { createT, loadLocaleCatalog, resolveLocale } from "@/i18n";
import { invoke } from "@/lib/api/host";
import { modeKey } from "./BrowserControlBar";

type State = { mode: string; pause: boolean; takeover: boolean };

export function PopupControls() {
  const [locale, setLocale] = useState(resolveLocale("en"));
  const [state, setState] = useState<State | null>(null);
  const tr = createT(locale);
  const update = async (op: string) => {
    try { setState(await invoke<State>("browser_popup_control", {op})); }
    catch { setState(null); }
  };
  useEffect(() => {
    const next = resolveLocale(location.hash.split("/").pop());
    void loadLocaleCatalog(next).then(() => setLocale(next));
    void update("state");
    const timer = window.setInterval(() => void update("state"), 1000);
    return () => window.clearInterval(timer);
  }, []);
  return (
    <div className="sw-popup-controls">
      <strong>AtlasBuddy</strong>
      <span>{state ? tr(modeKey(state.mode)) : tr("main.connecting")}</span>
      {state?.pause && <button type="button" onClick={() => void update("pause")}>{tr("side.browser.automation.pause")}</button>}
      {state?.takeover && <button type="button" onClick={() => void update("takeover")}>{tr("side.browser.automation.takeover")}</button>}
      <button type="button" onClick={() => void update("owner")}>{tr("side.browser.windows")} ↗</button>
    </div>
  );
}
