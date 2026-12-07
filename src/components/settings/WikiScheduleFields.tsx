/**
 * Settings → 知识库配置: when selected sessions are imported into the agent default library.
 */
import { useEffect, useMemo, useState } from "react";
import { Select } from "@/components/Select";
import { UiCheck, UiSwitch, formatSessionWhen } from "@/components/settings/shared";
import { intlLocale, type Vars } from "@/i18n";
import * as api from "@/lib/api";

type Tr = (key: string, vars?: Vars) => string;

type Schedule = {
  enabled: boolean;
  frequency: string;
  time: string;
  weekdays: number[];
  lastRunAt?: string | null;
  nextRunAt?: string | null;
  lastStatus?: string;
  lastError?: string;
};

function emptySchedule(): Schedule {
  return { enabled: false, frequency: "daily", time: "09:00", weekdays: [] };
}

function fromSettings(raw: api.AppSettings["wikiSessionSchedule"]): Schedule {
  return {
    enabled: raw?.enabled === true,
    frequency: raw?.frequency || "daily",
    time: raw?.time || "09:00",
    weekdays: raw?.weekdays ?? [],
    lastRunAt: raw?.lastRunAt,
    nextRunAt: raw?.nextRunAt,
    lastStatus: raw?.lastStatus,
    lastError: raw?.lastError,
  };
}

export function WikiScheduleFields({
  t,
  locale,
  rowHighlight,
}: {
  t: Tr;
  locale: string;
  rowHighlight: (anchorId: string) => string;
}) {
  const [schedule, setSchedule] = useState<Schedule>(emptySchedule());
  const [hasDefault, setHasDefault] = useState(true);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    if (!api.isTauri()) return;
    let stop = false;
    void api.settingsGet().then((settings) => {
      if (stop) return;
      setSchedule(fromSettings(settings.wikiSessionSchedule));
      setHasDefault((settings.wikiLibraries ?? []).some((library) => library.agentDefault));
    }).catch(() => {
      if (!stop) setError(t("wiki.pathInvalid"));
    });
    return () => {
      stop = true;
    };
  }, [t]);

  const timeOptions = useMemo(() => {
    const opts: { value: string; label: string }[] = [];
    for (let hour = 0; hour < 24; hour += 1) {
      for (const minute of [0, 30]) {
        const value = `${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`;
        opts.push({ value, label: value });
      }
    }
    if (schedule.time && !opts.some((option) => option.value === schedule.time)) {
      opts.unshift({ value: schedule.time, label: schedule.time });
    }
    return opts;
  }, [schedule.time]);

  const dayLabels = useMemo(() => {
    const format = new Intl.DateTimeFormat(intlLocale(locale), { weekday: "short" });
    return [0, 1, 2, 3, 4, 5, 6].map((day) => {
      const date = new Date(2026, 0, 4 + day);
      return format.format(date);
    });
  }, [locale]);

  const persist = async (next: Schedule) => {
    if (!api.isTauri() || saving) return;
    setSaving(true);
    setError("");
    setSchedule(next);
    try {
      const settings = await api.settingsGet();
      const saved = await api.settingsSet({ ...settings, wikiSessionSchedule: next });
      setSchedule(fromSettings(saved.wikiSessionSchedule));
      setHasDefault((saved.wikiLibraries ?? []).some((library) => library.agentDefault));
    } catch (err) {
      setError(err instanceof Error ? err.message : t("wiki.pathInvalid"));
    } finally {
      setSaving(false);
    }
  };

  const status = statusLabel(t, schedule.lastStatus, schedule.lastError);
  const last = schedule.lastRunAt ? formatSessionWhen(schedule.lastRunAt, locale) : t("wiki.scheduleNever");
  const next = schedule.enabled && schedule.nextRunAt
    ? formatSessionWhen(schedule.nextRunAt, locale)
    : t("wiki.scheduleNever");

  return (
    <div
      className={"settings-card" + rowHighlight("settings-anchor-wikiSchedule")}
      id="settings-anchor-wikiSchedule"
    >
      <div className="settings-row settings-row--stack">
        <div className="settings-row__text">
          <div className="settings-row__label">{t("wiki.scheduleTitle")}</div>
          <div className="settings-row__desc">{t("wiki.scheduleDesc")}</div>
        </div>
        {!hasDefault ? <p className="wiki-settings-empty">{t("wiki.scheduleNoLibrary")}</p> : null}
        <div className="wiki-session-source">
          <UiSwitch
            checked={schedule.enabled}
            disabled={saving}
            label={t("wiki.scheduleEnabled")}
            onChange={(enabled) => {
              void persist({ ...schedule, enabled });
            }}
          />
          <span className="settings-row__label">{t("wiki.scheduleEnabled")}</span>
        </div>
        <div className="wiki-session-source">
          <span className="settings-row__label">{t("wiki.scheduleFrequency")}</span>
          <Select
            value={schedule.frequency}
            options={[
              { value: "daily", label: t("wiki.scheduleDaily") },
              { value: "weekdays", label: t("wiki.scheduleWeekdaysFreq") },
              { value: "weekly", label: t("wiki.scheduleWeekly") },
              { value: "once", label: t("wiki.scheduleOnce") },
            ]}
            disabled={saving}
            onChange={(frequency) => {
              void persist({ ...schedule, frequency });
            }}
            aria-label={t("wiki.scheduleFrequency")}
          />
        </div>
        <div className="wiki-session-source">
          <span className="settings-row__label">{t("wiki.scheduleTime")}</span>
          <Select
            value={schedule.time}
            options={timeOptions}
            disabled={saving}
            onChange={(time) => {
              void persist({ ...schedule, time });
            }}
            aria-label={t("wiki.scheduleTime")}
          />
        </div>
        {schedule.frequency === "weekly" ? (
          <div className="wiki-schedule-days">
            {dayLabels.map((label, day) => (
              <UiCheck
                key={day}
                checked={schedule.weekdays.includes(day)}
                disabled={saving}
                ariaLabel={label}
                label={label}
                onChange={(on) => {
                  const weekdays = on
                    ? [...schedule.weekdays, day].sort((a, b) => a - b)
                    : schedule.weekdays.filter((item) => item !== day);
                  void persist({ ...schedule, weekdays });
                }}
              />
            ))}
          </div>
        ) : null}
        <p className="settings-row__desc">
          {t("wiki.scheduleLast")}: {last}
          {status ? ` · ${status}` : ""}
          {" · "}
          {t("wiki.scheduleNext")}: {next}
        </p>
        {error ? <p className="settings-row__desc" role="alert">{error}</p> : null}
      </div>
    </div>
  );
}

function statusLabel(t: Tr, status: string | undefined, lastError: string | undefined) {
  if (lastError === "wiki_schedule_no_library") return t("wiki.scheduleNoLibrary");
  if (status === "ok") return t("wiki.scheduleStatusOk");
  if (status === "empty") return t("wiki.scheduleStatusEmpty");
  if (status === "error") return t("wiki.scheduleStatusError");
  if (status === "running") return t("wiki.scheduleStatusRunning");
  return "";
}
