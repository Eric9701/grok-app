import { useEffect, useState, useSyncExternalStore } from "react";
import { createT, intlLocale, type Locale } from "@/i18n";
import { formatWorkDuration } from "@/lib/formatWorkDuration";
import { subscribeToolArguments, toolArgumentBytes, toolArgumentStart } from "@/lib/toolArgumentProgress";

export function ToolArgumentProgress({ id, locale }: { id: string; locale: Locale }) {
  const start = useSyncExternalStore(subscribeToolArguments, () => toolArgumentStart(id));
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (start === null) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [start]);
  if (start === null || now - start < 1000) return null;

  return (
    <div className="lobe-timeline-rail grok-thought__hint" aria-live="off">
      {createT(locale)("chat.toolArguments", {
        bytes: toolArgumentBytes(id).toLocaleString(intlLocale(locale)),
        duration: formatWorkDuration(Math.floor((now - start) / 1000), locale),
      })}
    </div>
  );
}
