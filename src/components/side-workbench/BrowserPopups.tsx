import { useEffect, useRef, useState } from "react";
import { createT, type Locale } from "@/i18n";
import { GlassModal } from "@/components/GlassModal";
import { isTauri } from "@/lib/api/host";
import {
  activeSideTab, openBrowserPopup, SIDE_TABS_MAX,
  type BrowserPopupRequest, type SideWorkbenchState,
} from "@/lib/sideWorkbench";

type Props = {
  locale: Locale | string;
  state: SideWorkbenchState;
  onChange: (state: SideWorkbenchState) => void;
};

export function BrowserPopups({ locale, state, onChange }: Props) {
  const tr = createT(locale as Locale);
  const [prompt, setPrompt] = useState<BrowserPopupRequest | null>(null);
  const latest = useRef({ state, onChange, prompt });
  latest.current = { state, onChange, prompt };
  const active = activeSideTab(state);
  const full = state.tabs.length >= SIDE_TABS_MAX;

  useEffect(() => {
    if (!isTauri()) return;
    let stopped = false;
    let off: (() => void) | undefined;
    void import("@tauri-apps/api/event").then(async ({ listen }) => {
      if (stopped) return;
      const done = await listen<BrowserPopupRequest>("side-browser://popup", ({ payload }) => {
        const current = latest.current;
        if (stopped || current.prompt || document.hidden || !payload) return;
        const parent = activeSideTab(current.state);
        if (parent?.kind !== "browser" || payload.label !== "resource-browser-" + parent.id) return;
        if (current.state.tabs.length >= SIDE_TABS_MAX) {
          setPrompt(payload);
          return;
        }
        const next = openBrowserPopup(current.state, payload);
        if (next === current.state) return;
        if (payload.confirm) {
          current.prompt = payload;
          setPrompt(payload);
        } else {
          current.state = next;
          current.onChange(next);
        }
      });
      if (stopped) done();
      else off = done;
    });
    return () => { stopped = true; off?.(); };
  }, []);

  useEffect(() => { setPrompt(null); }, [active?.id]);
  if (!prompt || active?.kind !== "browser" || prompt.label !== "resource-browser-" + active.id) return null;
  const close = () => setPrompt(null);
  return (
    <GlassModal
      open
      onClose={close}
      title={tr(full ? "side.browser.popupFull" : "side.browser.popupConfirm")}
      size="sm"
      closeLabel={tr("common.close")}
      footer={<>
        <button type="button" className="btn btn--ghost" onClick={close}>
          {tr(full ? "common.close" : "common.cancel")}
        </button>
        {!full && <button type="button" className="btn btn--solid" onClick={() => {
          close();
          onChange(openBrowserPopup(state, prompt));
        }}>{tr("common.confirm")}</button>}
      </>}
    >
      {!full && <p className="rp-modal-copy"><bdi>{new URL(prompt.url).origin}</bdi></p>}
    </GlassModal>
  );
}
