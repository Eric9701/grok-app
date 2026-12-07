/**
 * Format DeepSeek balance and Kimi Coding usage for footer / menu chips.
 * Amounts stay strings — never invent "0.00" or "0%".
 */

import type {
  ProviderBalanceLine,
  ProviderBalanceResult,
  ProviderPlanTier,
} from "@/lib/api";
import { formatQuotaRemainLabel } from "@/lib/accountQuotaHonesty";
import { formatQuotaResetTime } from "@/lib/accountUi";

/** Prefer CNY, then USD, else first row with a total. */
export function pickPrimaryBalance(
  balances?: ProviderBalanceLine[] | null,
): ProviderBalanceLine | null {
  if (!balances?.length) return null;
  const withTotal = balances.filter(
    (b) => typeof b.totalBalance === "string" && b.totalBalance.trim() !== "",
  );
  if (!withTotal.length) return null;
  const cny = withTotal.find((b) => b.currency.toUpperCase() === "CNY");
  if (cny) return cny;
  const usd = withTotal.find((b) => b.currency.toUpperCase() === "USD");
  if (usd) return usd;
  return withTotal[0] ?? null;
}

/** Footer one-liner: `110.00 CNY` or null when nothing honest to show. */
export function formatProviderBalanceLine(
  result: ProviderBalanceResult | null | undefined,
): string | null {
  if (!result?.ok) return null;
  const primary = pickPrimaryBalance(result.balances);
  if (!primary) return null;
  const total = primary.totalBalance.trim();
  if (!total) return null;
  const cur = primary.currency.trim();
  return cur ? `${total} ${cur}` : total;
}

/** Prefer the 5-hour window, then the weekly window. Monthly is shown beside them. */
export function pickDisplayPlanTier(
  tiers?: readonly ProviderPlanTier[] | null,
): ProviderPlanTier | null {
  if (!tiers?.length) return null;
  return (
    tiers.find((tier) => tier.name === "five_hour") ??
    tiers.find((tier) => tier.name === "weekly") ??
    null
  );
}

export function pickMonthlyPlanTier(
  tiers?: readonly ProviderPlanTier[] | null,
): ProviderPlanTier | null {
  return tiers?.find((tier) => tier.name === "monthly") ?? null;
}

/**
 * Remaining percent from a monthly `used_ratio`. Null when the ratio is
 * missing, not finite, or negative — a ratio of 0 is 100% remaining, and
 * a ratio at or above 1 is 0% remaining.
 */
export function remainingPercentFromUsedRatio(
  usedRatio: string | null | undefined,
): number | null {
  const raw = usedRatio?.trim() ?? "";
  if (!raw) return null;
  const ratio = Number(raw);
  if (!Number.isFinite(ratio) || ratio < 0) return null;
  const remaining = (1 - Math.min(ratio, 1)) * 100;
  if (!Number.isFinite(remaining)) return null;
  return Math.max(0, Math.min(100, remaining));
}

/**
 * Remaining / limit as a percent. Null when the numbers are missing, not
 * finite, negative, or the limit is not positive — callers then show the
 * raw remaining string instead of inventing 0%.
 */
export function planRemainingPercent(
  tier: Pick<ProviderPlanTier, "remaining" | "limit" | "usedRatio">,
): number | null {
  const fromRatio = remainingPercentFromUsedRatio(tier.usedRatio);
  if (fromRatio != null) return fromRatio;
  const limit = Number(tier.limit);
  const remaining = Number(tier.remaining);
  if (!Number.isFinite(limit) || !Number.isFinite(remaining)) return null;
  if (limit <= 0 || remaining < 0) return null;
  const pct = (remaining / limit) * 100;
  if (!Number.isFinite(pct)) return null;
  return Math.max(0, Math.min(100, pct));
}

/** Used share of a window, 0–100. Null when the probe did not give both numbers. */
export function planUsedPercent(
  tier: Pick<ProviderPlanTier, "remaining" | "limit" | "usedRatio">,
): number | null {
  const ratioRaw = tier.usedRatio?.trim() ?? "";
  if (ratioRaw) {
    const ratio = Number(ratioRaw);
    if (!Number.isFinite(ratio) || ratio < 0) return null;
    return Math.max(0, Math.min(100, ratio * 100));
  }
  const limit = Number(tier.limit);
  const remaining = Number(tier.remaining);
  if (!Number.isFinite(limit) || !Number.isFinite(remaining)) return null;
  if (limit <= 0 || remaining < 0 || remaining > limit) return null;
  return ((limit - remaining) / limit) * 100;
}

/** Integer used percent. A real 0% or 100% stays. */
export function formatPlanUsedPercent(
  tier: Pick<ProviderPlanTier, "remaining" | "limit" | "usedRatio">,
): string | null {
  const pct = planUsedPercent(tier);
  if (pct == null) return null;
  return `${Math.round(pct)}%`;
}

/** Used at or above this share is shown in red. */
export const QUOTA_USED_HIGH_PERCENT = 80;

export function isQuotaUsedHigh(percent: number): boolean {
  return Number.isFinite(percent) && Math.round(percent) >= QUOTA_USED_HIGH_PERCENT;
}

/**
 * Time until reset, in the compact form `51m`, `1h8m`, `4d23h`.
 * A reset already in the past is `0m`. Unparseable values are omitted.
 */
export function formatResetCountdown(
  resetsAt: string | null | undefined,
  now = Date.now(),
): string | null {
  const raw = resetsAt?.trim() ?? "";
  if (!raw) return null;
  let target = Date.parse(raw);
  if (!Number.isFinite(target) && /^\d+(\.\d+)?$/.test(raw)) {
    const n = Number(raw);
    if (Number.isFinite(n) && n > 0) {
      target = n < 1_000_000_000_000 ? n * 1000 : n;
    }
  }
  if (!Number.isFinite(target)) return null;
  const ms = Math.max(0, target - now);
  const totalMin = Math.floor(ms / 60_000);
  const days = Math.floor(totalMin / (60 * 24));
  const hours = Math.floor((totalMin % (60 * 24)) / 60);
  const mins = totalMin % 60;
  if (days > 0) return `${days}d${hours}h`;
  if (hours > 0) return `${hours}h${mins}m`;
  return `${mins}m`;
}

/** How long ago the quota probe finished, in the UI locale. */
export function formatQuotaFetchedAgo(
  fetchedAt: number,
  now: number,
  locale: string,
): string | null {
  if (!Number.isFinite(fetchedAt) || !Number.isFinite(now)) return null;
  const sec = Math.round((fetchedAt - now) / 1000);
  const abs = Math.abs(sec);
  const rtf = new Intl.RelativeTimeFormat(locale, { numeric: "auto" });
  if (abs < 45) return rtf.format(0, "second");
  if (abs < 3600) return rtf.format(Math.round(sec / 60), "minute");
  if (abs < 86400) return rtf.format(Math.round(sec / 3600), "hour");
  return rtf.format(Math.round(sec / 86400), "day");
}

/** `94%` when the ratio is known, otherwise the raw remaining string. */
export function formatPlanTierRemain(
  tier: Pick<ProviderPlanTier, "remaining" | "limit" | "usedRatio">,
): string | null {
  const pct = planRemainingPercent(tier);
  if (pct != null) return formatQuotaRemainLabel(pct);
  const remaining = tier.remaining.trim();
  return remaining || null;
}

/** Locale clock when the reset value parses; otherwise the raw string. */
export function formatPlanReset(
  resetsAt: string | null | undefined,
  locale: string,
): string | null {
  const raw = resetsAt?.trim() ?? "";
  if (!raw) return null;
  const formatted = formatQuotaResetTime(raw, locale);
  if (formatted) return formatted;
  if (/^\d+(\.\d+)?$/.test(raw)) {
    const n = Number(raw);
    if (!Number.isFinite(n) || n <= 0) return null;
    const ms = n < 1_000_000_000_000 ? n * 1000 : n;
    const fromNumber = formatQuotaResetTime(new Date(ms).toISOString(), locale);
    return fromNumber || null;
  }
  return raw;
}

/**
 * Model-list rows stay blank when the section is not DeepSeek or Kimi Coding,
 * or when the key is missing or its `ENC(...)` payload does not decrypt.
 */
export function isQuietModelQuotaMiss(
  result: ProviderBalanceResult | null | undefined,
): boolean {
  if (!result) return true;
  if (result.kind === "unsupported" || result.errorKind === "unsupported") {
    return true;
  }
  if (!result.ok && /api_key is required/i.test(result.error ?? "")) return true;
  return false;
}

function planWindowLabel(
  name: string,
  opts: { fiveHour: string; weekly: string; monthly: string },
): string {
  if (name === "five_hour") return opts.fiveHour;
  if (name === "weekly") return opts.weekly;
  if (name === "monthly") return opts.monthly;
  return "";
}

function formatPlanWindowChip(
  tier: ProviderPlanTier,
  opts: { locale: string; fiveHour: string; weekly: string; monthly: string },
): string | null {
  const remain = formatPlanTierRemain(tier);
  if (!remain) return null;
  const reset = formatPlanReset(tier.resetsAt, opts.locale);
  return [planWindowLabel(tier.name, opts), remain, reset]
    .filter((part) => part && part.trim())
    .join(" · ");
}

/** Sidebar / menu chip: DeepSeek amount, or Kimi windows + remaining + reset. */
export function formatProviderQuotaChip(
  result: ProviderBalanceResult | null | undefined,
  opts: { locale: string; fiveHour: string; weekly: string; monthly: string },
): string | null {
  if (!result?.ok) return null;
  if (result.kind === "plan") {
    const primary = pickDisplayPlanTier(result.tiers);
    const monthly = pickMonthlyPlanTier(result.tiers);
    const parts = [primary, monthly]
      .filter((tier): tier is ProviderPlanTier => tier != null)
      .map((tier) => formatPlanWindowChip(tier, opts))
      .filter((part): part is string => Boolean(part));
    return parts.length ? parts.join(" · ") : null;
  }
  return formatProviderBalanceLine(result);
}

/** Compact detail: `赠送 10.00 · 充值 100.00` style parts (caller localizes labels). */
export function formatProviderBalanceDetailParts(
  result: ProviderBalanceResult | null | undefined,
): { granted: string; toppedUp: string; currency: string } | null {
  if (!result?.ok) return null;
  const primary = pickPrimaryBalance(result.balances);
  if (!primary) return null;
  return {
    granted: primary.grantedBalance.trim(),
    toppedUp: primary.toppedUpBalance.trim(),
    currency: primary.currency.trim(),
  };
}

/** Session memory cache entry for active-provider balance. */
export type ProviderBalanceCache = {
  providerId: string;
  fetchedAt: number;
  result: ProviderBalanceResult;
};

export const PROVIDER_BALANCE_TTL_MS = 5 * 60 * 1000;

export function isProviderBalanceCacheFresh(
  cache: ProviderBalanceCache | null | undefined,
  providerId: string | null | undefined,
  now = Date.now(),
): boolean {
  if (!cache || !providerId) return false;
  if (cache.providerId !== providerId) return false;
  if (!cache.result.ok) return false;
  return now - cache.fetchedAt < PROVIDER_BALANCE_TTL_MS;
}
