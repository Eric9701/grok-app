import { useEffect, useState } from "react";
import * as api from "@/lib/api";
import { useSettingsModel } from "@/providers/SettingsModelContext";
import { UiCheck } from "./shared";

const inherit: api.TokenControls = {
  suppressTurnSummary: false,
  suppressTitleRefresh: false,
  autoCompactPercent: null,
  mcpOutputBytes: null,
};

// Older settings may not have tokenControls. Match the native default,
// while keeping the explicit “inherit CLI” action independent.
const defaults = { ...inherit, suppressTurnSummary: true };

export function TokenControlsRow() {
  const { t, rowHighlight } = useSettingsModel();
  const [draft, setDraft] = useState(defaults);
  const [saved, setSaved] = useState(defaults);
  const [live, setLive] = useState<api.EffectiveTokenControls | null>(null);
  const [busy, setBusy] = useState(true);
  const [loaded, setLoaded] = useState(false);
  const [failed, setFailed] = useState(false);
  const [retry, setRetry] = useState(0);

  useEffect(() => {
    let active = true;
    setBusy(true);
    setFailed(false);
    api.settingsGet().then((settings) => {
      if (!active) return;
      const controls = settings.tokenControls ?? defaults;
      setDraft(controls);
      setSaved(controls);
      setLoaded(true);
    }).catch(() => {
      if (active) setFailed(true);
    }).finally(() => {
      if (active) setBusy(false);
    });
    return () => { active = false; };
  }, [retry]);

  const refresh = async () => {
    try {
      setLive(await api.activeTokenControls());
    } catch {
      setLive(null);
    }
  };
  useEffect(() => { void refresh(); }, []);

  async function save(skipOnly = false) {
    setBusy(true);
    setFailed(false);
    try {
      const current = await api.settingsGet();
      const tokenControls = skipOnly
        ? { ...(current.tokenControls ?? defaults), suppressTurnSummary: true }
        : draft;
      const result = await api.settingsSet({ ...current, tokenControls });
      const controls = result.tokenControls ?? defaults;
      setDraft(controls);
      setSaved(controls);
      await refresh();
    } catch {
      setFailed(true);
    } finally {
      setBusy(false);
    }
  }

  const disabled = !loaded || busy;
  const dirty = (Object.keys(inherit) as (keyof api.TokenControls)[]).some(k => draft[k] !== saved[k]);
  const flag = (on: boolean) => t(on ? "settings.tokenOn" : "settings.tokenOff");
  return (
    <div id="settings-anchor-tokenControls"
      className={"settings-row settings-row--stack" + rowHighlight("settings-anchor-tokenControls")}>
      <div className="settings-row__text">
        <div className="settings-row__label">{t("settings.tokenControls")}</div>
        <div className="settings-row__desc">{t("settings.tokenHint")}</div>
        {loaded && !saved.suppressTurnSummary && !dirty && (
          <button className="btn btn--ghost btn--sm" type="button" disabled={disabled}
            onClick={() => void save(true)}>
            {t("settings.tokenSkipRecommended")}
          </button>
        )}
      </div>
      <form className="settings-row__text" onSubmit={(e) => { e.preventDefault(); if (dirty && !disabled) void save(); }}>
        {(["suppressTurnSummary", "suppressTitleRefresh"] as const).map((key) => (
          <div key={key} className="settings-row__actions">
            <UiCheck
              label={t(key === "suppressTurnSummary" ? "settings.skipSummary" : "settings.skipTitle")}
              disabled={disabled}
              checked={draft[key]}
              onChange={value => setDraft(prev => ({ ...prev, [key]: value }))}
            />
          </div>
        ))}
        {(["autoCompactPercent", "mcpOutputBytes"] as const).map((key) => (
          <label className="settings-row__actions" key={key}>
            {t(key === "autoCompactPercent" ? "settings.compactPercent" : "settings.mcpBytes")}
            <input type="number" className="settings-input" disabled={disabled}
              min={1} max={key === "autoCompactPercent" ? 100 : 4294967295} step={1}
              placeholder={t("settings.tokenInherit")} value={draft[key] ?? ""}
              onChange={(e) => {
                const value = e.target.value === "" ? null : e.target.valueAsNumber;
                setDraft(prev => ({ ...prev, [key]: value }));
              }}
            />
          </label>
        ))}
        <div className="settings-row__actions">
          <button type="submit" className="btn btn--primary btn--sm" disabled={disabled || !dirty}>
            {t("common.save")}
          </button>
          <button type="button" className="btn btn--ghost btn--sm" disabled={disabled} onClick={() => setDraft(inherit)}>
            {t("settings.tokenInherit")}
          </button>
          {failed && <span className="settings-row__desc is-danger" role="alert">{t("activity.failed")}</span>}
          {failed && !loaded && <button type="button" className="btn btn--ghost btn--sm" onClick={() => setRetry(v => v + 1)}>
            {t("ui.errorBoundary.retry")}
          </button>}
        </div>
      </form>
      <div className="settings-row__actions">
        <span className="settings-row__desc" role="status">
          {live ? t("settings.tokenLive", {
            turns: live.maxTurns == null ? "∞" : String(live.maxTurns),
            summary: flag(live.turnSummary), title: flag(live.titleRefresh),
          }) : t("settings.tokenUnknown")}
        </span>
        <button type="button" className="btn btn--ghost btn--sm" onClick={() => void refresh()}>
          {t("settings.atlasEndpoints.refresh")}
        </button>
      </div>
    </div>
  );
}
