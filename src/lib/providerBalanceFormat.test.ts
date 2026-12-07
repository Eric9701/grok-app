import { describe, expect, it } from "vitest";
import type { ProviderBalanceResult } from "@/lib/api";
import {
  formatPlanTierRemain,
  formatProviderBalanceLine,
  formatPlanUsedPercent,
  formatProviderQuotaChip,
  formatQuotaFetchedAgo,
  formatResetCountdown,
  isQuotaUsedHigh,
  planUsedPercent,
  remainingPercentFromUsedRatio,
  isQuietModelQuotaMiss,
  isProviderBalanceCacheFresh,
  pickPrimaryBalance,
  planRemainingPercent,
  PROVIDER_BALANCE_TTL_MS,
} from "./providerBalanceFormat";

const okCny: ProviderBalanceResult = {
  kind: "balance",
  provider: "deepseek",
  endpoint: "https://api.deepseek.com/user/balance",
  ok: true,
  latencyMs: 12,
  isAvailable: true,
  balances: [
    {
      currency: "CNY",
      totalBalance: "110.00",
      grantedBalance: "10.00",
      toppedUpBalance: "100.00",
    },
  ],
};

describe("pickPrimaryBalance / formatProviderBalanceLine", () => {
  it("formats DeepSeek CNY fixture", () => {
    expect(pickPrimaryBalance(okCny.balances)?.totalBalance).toBe("110.00");
    expect(formatProviderBalanceLine(okCny)).toBe("110.00 CNY");
  });

  it("prefers CNY over USD", () => {
    const multi: ProviderBalanceResult = {
      ...okCny,
      balances: [
        {
          currency: "USD",
          totalBalance: "1.00",
          grantedBalance: "0",
          toppedUpBalance: "1.00",
        },
        {
          currency: "CNY",
          totalBalance: "110.00",
          grantedBalance: "10.00",
          toppedUpBalance: "100.00",
        },
      ],
    };
    expect(formatProviderBalanceLine(multi)).toBe("110.00 CNY");
  });

  it("never invents zero on failure or empty", () => {
    expect(
      formatProviderBalanceLine({ ...okCny, ok: false, balances: undefined }),
    ).toBeNull();
    expect(
      formatProviderBalanceLine({
        ...okCny,
        balances: [],
      }),
    ).toBeNull();
  });
});

describe("Kimi Coding plan chip", () => {
  const kimiPlan: ProviderBalanceResult = {
    kind: "plan",
    provider: "kimi",
    endpoint: "https://api.kimi.com/coding/v1/usages",
    ok: true,
    latencyMs: 8,
    tiers: [
      {
        name: "weekly",
        remaining: "250",
        limit: "1000",
        resetsAt: "2026-12-10T00:00:00Z",
      },
      {
        name: "five_hour",
        remaining: "40",
        limit: "100",
        resetsAt: "2026-12-03T10:00:00Z",
      },
    ],
  };

  it("prefers the 5-hour window and shows a percent", () => {
    expect(planRemainingPercent(kimiPlan.tiers![1]!)).toBe(40);
    expect(formatPlanTierRemain(kimiPlan.tiers![1]!)).toBe("40%");
    const line = formatProviderQuotaChip(kimiPlan, {
      locale: "en",
      fiveHour: "5-hour",
      weekly: "Weekly",
      monthly: "Monthly",
    });
    expect(line?.startsWith("5-hour · 40%")).toBe(true);
    expect(line).toContain("·");
  });

  it("appends the monthly pool as remaining percent", () => {
    const line = formatProviderQuotaChip(
      {
        ...kimiPlan,
        tiers: [
          ...kimiPlan.tiers!,
          {
            name: "monthly",
            remaining: "",
            limit: "",
            usedRatio: "0.1505",
            resetsAt: "2026-12-07T00:00:00Z",
          },
        ],
      },
      { locale: "en", fiveHour: "5-hour", weekly: "Weekly", monthly: "Monthly" },
    );
    expect(line?.startsWith("5-hour · 40%")).toBe(true);
    expect(line).toContain("Monthly · 85%");
  });

  it("shows used percent and a compact reset countdown", () => {
    const fiveHour = kimiPlan.tiers![1]!;
    expect(planUsedPercent(fiveHour)).toBe(60);
    expect(formatPlanUsedPercent(fiveHour)).toBe("60%");
    expect(isQuotaUsedHigh(80)).toBe(true);
    expect(isQuotaUsedHigh(79.5)).toBe(true);
    expect(isQuotaUsedHigh(79.4)).toBe(false);
    expect(planUsedPercent({ remaining: "", limit: "", usedRatio: "0.8" })).toBe(80);
    expect(planUsedPercent({ remaining: "10", limit: "0" })).toBeNull();
    const resetAt = "2026-12-03T10:51:00Z";
    const now = Date.parse("2026-12-03T10:00:00Z");
    expect(formatResetCountdown(resetAt, now)).toBe("51m");
    expect(
      formatResetCountdown("2026-12-03T11:55:00Z", now),
    ).toBe("1h55m");
    expect(
      formatResetCountdown("2026-12-08T09:00:00Z", now),
    ).toBe("4d23h");
    expect(formatResetCountdown("2026-12-03T09:00:00Z", now)).toBe("0m");
    expect(formatQuotaFetchedAgo(now - 60_000, now, "zh")).toContain("分钟");
  });

  it("shows a monthly-only plan without inventing a count", () => {
    expect(remainingPercentFromUsedRatio("0")).toBe(100);
    expect(remainingPercentFromUsedRatio("1")).toBe(0);
    expect(remainingPercentFromUsedRatio("1.4")).toBe(0);
    expect(remainingPercentFromUsedRatio("-0.1")).toBeNull();
    expect(remainingPercentFromUsedRatio("")).toBeNull();
    const line = formatProviderQuotaChip(
      {
        ...kimiPlan,
        tiers: [
          {
            name: "monthly",
            remaining: "",
            limit: "",
            usedRatio: "0.1505",
          },
        ],
      },
      { locale: "en", fiveHour: "5-hour", weekly: "Weekly", monthly: "Monthly" },
    );
    expect(line?.startsWith("Monthly · 85%")).toBe(true);
    expect(line).not.toContain("0.00");
  });

  it("shows the raw remaining when the ratio is not a percent", () => {
    expect(
      formatPlanTierRemain({ remaining: "12", limit: "0" }),
    ).toBe("12");
    expect(
      formatPlanTierRemain({ remaining: "-1", limit: "10" }),
    ).toBe("-1");
    expect(planRemainingPercent({ remaining: "0", limit: "10" })).toBe(0);
  });

  it("does not invent a chip when the probe failed", () => {
    expect(
      formatProviderQuotaChip(
        { ...kimiPlan, ok: false },
        { locale: "en", fiveHour: "5-hour", weekly: "Weekly", monthly: "Monthly" },
      ),
    ).toBeNull();
  });

  it("hides unsupported and missing-key probes on a model row", () => {
    expect(
      isQuietModelQuotaMiss({
        ...kimiPlan,
        ok: false,
        kind: "unsupported",
        errorKind: "unsupported",
      }),
    ).toBe(true);
    expect(
      isQuietModelQuotaMiss({
        ...kimiPlan,
        ok: false,
        error: "api_key is required to query usage",
        errorKind: "auth",
      }),
    ).toBe(true);
    expect(isQuietModelQuotaMiss(kimiPlan)).toBe(false);
  });

  it("keeps the DeepSeek amount on the shared chip helper", () => {
    expect(
      formatProviderQuotaChip(okCny, {
        locale: "en",
        fiveHour: "5-hour",
        weekly: "Weekly",
        monthly: "Monthly",
      }),
    ).toBe("110.00 CNY");
  });
});

describe("isProviderBalanceCacheFresh", () => {
  it("respects provider id and TTL", () => {
    const now = 1_000_000;
    const cache = {
      providerId: "deepseek",
      fetchedAt: now - 1000,
      result: okCny,
    };
    expect(isProviderBalanceCacheFresh(cache, "deepseek", now)).toBe(true);
    expect(isProviderBalanceCacheFresh(cache, "amux", now)).toBe(false);
    expect(
      isProviderBalanceCacheFresh(
        { ...cache, fetchedAt: now - PROVIDER_BALANCE_TTL_MS - 1 },
        "deepseek",
        now,
      ),
    ).toBe(false);
  });
});
