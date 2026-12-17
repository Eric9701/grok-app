import { useCallback, useEffect, useState } from "react";
import * as api from "@/lib/api";
import type { BrowserReadiness } from "@/lib/api/browserAutomation";
import type { BrowserSitePolicy } from "@/lib/api/settings";
import { useSettingsModel } from "@/providers/SettingsModelContext";
import { UiCheck } from "./shared";

const initialPolicy: BrowserSitePolicy = { scope: "local", sites: [] };
const scopes = [
  ["local", "settings.browserScopeLocal"],
  ["trusted", "settings.browserScopeTrusted"],
  ["all", "settings.browserScopeAll"],
] as const;

/** Runtime → tools switch. The card loads and saves settings itself. */
export function BrowserAutomationSettingsCard() {
  const { t, rowHighlight } = useSettingsModel();
  const [enabled, setEnabled] = useState(false);
  const [readiness, setReadiness] = useState<BrowserReadiness | null>(null);
  const [policy, setPolicy] = useState(initialPolicy);
  const [pattern, setPattern] = useState("");
  const [interactive, setInteractive] = useState(false);
  const [failed, setFailed] = useState(false);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    if (!api.isTauri()) return;
    try {
      const settings = await api.settingsGet();
      setEnabled(!!settings.browserAutomationEnabled);
      setPolicy(settings.browserAutomationPolicy ?? initialPolicy);
      setReadiness(await api.browserAutomationReadiness());
    } catch {
      /* keep the last switch position */
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const save = async (
    update: boolean | ((prev: BrowserSitePolicy) => BrowserSitePolicy),
  ) => {
    if (!api.isTauri() || busy) return false;
    setBusy(true);
    setFailed(false);
    try {
      const current = await api.settingsGet();
      const patch = typeof update === "boolean"
        ? { browserAutomationEnabled: update }
        : { browserAutomationPolicy: update(current.browserAutomationPolicy ?? initialPolicy) };
      await api.settingsSet({ ...current, ...patch });
      await refresh();
      return true;
    } catch {
      setFailed(true);
      await refresh();
      return false;
    } finally {
      setBusy(false);
    }
  };

  const add = async () => {
    if (!pattern.trim()) return;
    const site: BrowserSitePolicy["sites"][number] = {
      pattern: pattern.trim(),
      access: interactive ? "interact" : "read",
    };
    if (await save((prev) => ({ ...prev, sites: [...prev.sites, site] }))) {
      setPattern("");
      setInteractive(false);
    }
  };

  const reason = readiness?.reasonKey || "settings.browserAutomationOff";

  return (
    <div
      className={"settings-card" + rowHighlight("settings-anchor-browser-automation")}
      id="settings-anchor-browser-automation"
      data-testid="settings-browser-automation"
    >
      <div className="settings-row">
        <div className="settings-row__text">
          <div className="settings-row__label">{t("settings.browserAutomation")}</div>
          <div className="settings-row__desc">{t("settings.browserAutomationDesc")}</div>
        </div>
        <UiCheck
          checked={enabled}
          disabled={busy}
          onChange={(next) => void save(next)}
          ariaLabel={t("settings.browserAutomation")}
        />
      </div>
      {enabled && (
        <div className="settings-row settings-row--stack">
          <div className="settings-row__actions">
            {scopes.map(([scope, key]) => (
              <button
                type="button"
                key={scope}
                disabled={busy}
                aria-pressed={scope === policy.scope}
                className={"btn btn--sm " + (scope === policy.scope ? "btn--solid" : "btn--ghost")}
                onClick={() => void save((prev) => ({ ...prev, scope }))}
              >
                {t(key)}
              </button>
            ))}
          </div>
          {policy.scope !== "local" && (
            <>
              <div className="settings-row__label">{t("settings.browserSites")}</div>
              <div className="settings-row__desc">{t("settings.browserSiteHint")}</div>
              {policy.sites.map(({ pattern: site, access }) => (
                <div key={site} className="settings-row__actions">
                  <bdi style={{ overflowWrap: "anywhere" }}>{site}</bdi>
                  {access === "read" && <span>{t("side.browser.automation.readOnly")}</span>}
                  <UiCheck
                    checked={access === "interact"}
                    disabled={busy}
                    label={t("side.browser.automation.interactive")}
                    ariaLabel={site + " " + t("side.browser.automation.interactive")}
                    onChange={(allow) => void save((prev) => ({
                      ...prev,
                      sites: prev.sites.map((rule) => rule.pattern === site
                        ? { ...rule, access: allow ? "interact" : "read" }
                        : rule),
                    }))}
                  />
                  <button
                    type="button"
                    className="btn btn--ghost btn--sm"
                    disabled={busy}
                    onClick={() => void save((prev) => ({
                      ...prev, sites: prev.sites.filter((item) => item.pattern !== site),
                    }))}
                  >
                    {t("project.remove")}
                  </button>
                </div>
              ))}
              <input
                className="settings-input"
                aria-label={t("side.browser.automation.grantOrigin")}
                placeholder="https://*.example.org"
                value={pattern}
                autoCapitalize="none"
                spellCheck={false}
                disabled={busy}
                onChange={(event) => { setPattern(event.target.value); setFailed(false); }}
              />
              <div className="settings-row__actions">
                <UiCheck
                  checked={interactive}
                  disabled={busy}
                  onChange={setInteractive}
                  label={t("side.browser.automation.interactive")}
                />
                <button
                  type="button"
                  className="btn btn--solid btn--sm"
                  disabled={busy || !pattern.trim()}
                  onClick={() => void add()}
                >
                  {t("composer.add")}
                </button>
              </div>
            </>
          )}
        </div>
      )}
      {failed && <div role="alert" className="settings-row__hint">{t("settings.browserSiteError")}</div>}
      <div className="settings-row settings-row--stack">
        <div className="settings-row__text">
          <div className="settings-row__desc">{t(reason)}</div>
          <div className="settings-row__desc">{t("settings.browserAutomationApplyHint")}</div>
        </div>
      </div>
    </div>
  );
}
