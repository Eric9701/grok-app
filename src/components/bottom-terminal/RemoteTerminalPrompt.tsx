import { useEffect, useRef, useState } from "react";
import { GlassModal } from "@/components/GlassModal";
import { createT, type Locale } from "@/i18n";
import { invoke, isDesktopHost, listen } from "@/lib/api/host";
import { address, profiles, type RemoteProfile } from "@/lib/remoteProfiles";

type Notice = { chat: string; id: string };
type Prompt = Notice & { name: string; profile?: RemoteProfile };

function lookup(name: string) {
  const matches = profiles().filter(p => p.name === name);
  if (matches.length === 1) return matches[0];
}

function requestName({ chat, id }: Notice, consume: boolean) {
  return invoke<string>("remote_terminal_request", { chat, id, consume });
}

/** Lives outside the lazy terminal panel so requests work before its first open. */
export function RemoteTerminalPrompt({ chat, locale, addTab }: {
  chat?: string | null;
  locale: Locale | string;
  addTab: (profile: RemoteProfile, owner: string) => void;
}) {
  const tr = createT(locale as Locale);
  const [prompt, setPrompt] = useState<Prompt | null>(null);
  const [busy, setBusy] = useState(false);
  const active = useRef(chat);
  active.current = chat;

  useEffect(() => {
    setPrompt(null);
    if (!chat || !isDesktopHost()) return;
    let disposed = false;
    let timer: number | undefined;
    const off = listen<Notice>("remote-terminal://request", async notice => {
      if (disposed || notice.chat !== chat) return;
      try {
        // The event is just a wake-up. Only the host knows the requested name.
        const name = await requestName(notice, false);
        if (disposed) return;
        setPrompt({ chat, id: notice.id, name, profile: lookup(name) });
        window.clearTimeout(timer);
        timer = window.setTimeout(() => setPrompt(null), 60000);
      } catch { /* expired or the requesting chat is no longer active */ }
    });
    return () => {
      disposed = true;
      window.clearTimeout(timer);
      void off.then(fn => fn()).catch(() => undefined);
    };
  }, [chat]);

  async function decide(approve: boolean) {
    if (!prompt || busy) return;
    setBusy(true);
    try {
      const name = await requestName(prompt, true);
      const p = lookup(name);
      if (approve && active.current === prompt.chat && p && name === prompt.name &&
          JSON.stringify(p) === JSON.stringify(prompt.profile)) {
        addTab(p, prompt.chat);
      }
    } catch { /* fail closed on timeout or context switch */ }
    finally {
      setPrompt(prev => prev?.id === prompt.id ? null : prev);
      setBusy(false);
    }
  }
  if (!prompt || chat !== prompt.chat) return null;
  const p = prompt.profile;
  return <GlassModal wrapBody open title={tr("remote.title")} size="md" closeLabel={tr("common.close")}
    onClose={() => void decide(false)}
    footer={<>
      <button className="btn btn--ghost" type="button" disabled={busy} onClick={() => void decide(false)}>{tr("common.cancel")}</button>
      {p && <button className="btn btn--primary" type="button" disabled={busy} onClick={() => void decide(true)}>{tr("settings.netProbe.target.connect")}</button>}
    </>}>
    <p>{tr(p ? "remote.request" : "remote.missing")}</p>
    <strong><bdi>{prompt.name}</bdi></strong>
    {p && <>
      <p>{p.kind === "ssh" ? "SSH" : "JumpServer"} · <bdi>{address(p)}</bdi></p>
      {p.keyPath && <p>{tr("remote.key")} · <bdi>{p.keyPath}</bdi></p>}
      {p.legacyHostKey && <p>{tr("jump.legacyWarning")}</p>}
    </>}
  </GlassModal>;
}
