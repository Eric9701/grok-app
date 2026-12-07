/**
 * Remaining DeepSeek balance or Kimi Coding usage on one available-model row.
 * Sections that are not those vendors, or whose key is missing or cannot be
 * decrypted, render nothing.
 */
import { useEffect, useMemo, useState } from "react";
import { IconAlertTriangle, IconClock } from "@/components/icons";
import { createT, intlLocale, type Locale, type MessageKey, type Vars } from "@/i18n";
import * as api from "@/lib/api";
import {
  classifyProviderBalanceError,
  providerBalanceErrorMessageKey,
} from "@/lib/providerBalanceHonesty";
import {
  formatPlanUsedPercent,
  formatProviderBalanceLine,
  formatQuotaFetchedAgo,
  formatResetCountdown,
  isQuietModelQuotaMiss,
  isQuotaUsedHigh,
  planUsedPercent,
} from "@/lib/providerBalanceFormat";

const WINDOW_ORDER = ["five_hour", "weekly", "monthly"] as const;

function quotaErrorText(
  result: api.ProviderBalanceResult | null,
  failed: boolean,
  t: (key: MessageKey, vars?: Vars) => string,
): string | null {
  if (failed) return t("prov.balance.err.network");
  if (!result || result.ok || isQuietModelQuotaMiss(result)) return null;
  const kind = classifyProviderBalanceError({
    errorKind: result.errorKind,
    error: result.error,
    isTauri: true,
  });
  const key = providerBalanceErrorMessageKey(kind) as MessageKey;
  return kind === "other"
    ? t("prov.balance.err.other", { detail: result.error ?? "" })
    : t(key);
}

export function ModelListQuota({
  modelId,
  locale,
  reloadToken = 0,
}: {
  modelId: string;
  locale: Locale;
  reloadToken?: number;
}) {
  const t = useMemo(() => createT(locale), [locale]);
  const [result, setResult] = useState<api.ProviderBalanceResult | null>(null);
  const [failed, setFailed] = useState(false);
  const [fetchedAt, setFetchedAt] = useState<number | null>(null);
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    if (!api.isTauri()) return;
    let cancelled = false;
    setFailed(false);
    void api
      .providersBalance({ providerId: modelId })
      .then((next) => {
        if (!cancelled) {
          setResult(next);
          setFetchedAt(Date.now());
        }
      })
      .catch(() => {
        if (!cancelled) {
          setResult(null);
          setFetchedAt(null);
          setFailed(true);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [modelId, reloadToken]);

  useEffect(() => {
    if (fetchedAt == null) return;
    const timer = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(timer);
  }, [fetchedAt]);

  const errorText = quotaErrorText(result, failed, t);
  if (errorText) {
    return (
      <span className="settings-models-list__quota settings-models-list__quota--error">
        <IconAlertTriangle size={14} title={errorText} />
      </span>
    );
  }
  if (!result || isQuietModelQuotaMiss(result)) return null;

  const ago =
    fetchedAt == null
      ? null
      : formatQuotaFetchedAgo(fetchedAt, now, intlLocale(locale));
  const labels: Record<(typeof WINDOW_ORDER)[number], string> = {
    five_hour: t("prov.balance.tier.fiveHour"),
    weekly: t("prov.balance.tier.weekly"),
    monthly: t("prov.balance.tier.monthly"),
  };
  const windows =
    result.kind === "plan"
      ? WINDOW_ORDER.flatMap((name) => {
          const tier = result.tiers?.find((item) => item.name === name);
          if (!tier) return [];
          const used = planUsedPercent(tier);
          const pct = formatPlanUsedPercent(tier);
          if (used == null || !pct) return [];
          return [
            {
              name,
              label: labels[name],
              pct,
              high: isQuotaUsedHigh(used),
              countdown: formatResetCountdown(tier.resetsAt, now),
            },
          ];
        })
      : [];
  const balanceLine =
    result.kind === "plan" ? null : formatProviderBalanceLine(result);
  if (!windows.length && !balanceLine) return null;

  return (
    <span className="settings-models-list__quota">
      {windows.map((window) => (
        <span key={window.name} className="settings-models-list__quota-win">
          <span>
            {window.label}:{" "}
            <span
              className={
                "settings-models-list__quota-pct" +
                (window.high ? " settings-models-list__quota-pct--high" : "")
              }
            >
              {window.pct}
            </span>
          </span>
          {window.countdown ? (
            <span className="settings-models-list__quota-eta">
              <IconClock size={12} />
              {window.countdown}
            </span>
          ) : null}
        </span>
      ))}
      {balanceLine ? <span>{balanceLine}</span> : null}
      {ago ? (
        <span className="settings-models-list__quota-ago" title={ago}>
          <IconClock size={12} />
          {ago}
        </span>
      ) : null}
    </span>
  );
}
