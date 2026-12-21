import { useLayoutEffect, useState } from "react";
import { UiCheck } from "@/components/settings/shared";
import { GlassModal } from "@/components/GlassModal";
import { createT, type Locale } from "@/i18n";
import { invoke, isDesktopHost } from "@/lib/api/host";
import {
  type RemoteProfile, type AliasChoice, blankRemote, address, connectionProfile,
  validProfile, profiles, saveProfiles, loadAliases, visibleProfiles,
} from "@/lib/remoteProfiles";

type Props = {
  onOpenChange?: (open: boolean) => void;
  locale: Locale | string;
  connect: (profile: RemoteProfile) => void | Promise<boolean>;
};

export function RemoteConnect({ locale, connect, onOpenChange }: Props) {
  const tr = createT(locale as Locale);
  const [page, setPage] = useState<"list" | "edit" | "import" | null>(null);
  const open = !!page;
  useLayoutEffect(() => {
    onOpenChange?.(open);
    return () => onOpenChange?.(false);
  }, [open, onOpenChange]);
  const [saved, setSaved] = useState<RemoteProfile[]>([]);
  const [draft, setDraft] = useState(blankRemote);
  const [editing, setEditing] = useState<string | null>(null);
  const [remove, setRemove] = useState<string | null>(null);
  const [error, setError] = useState(false);
  const [busy, setBusy] = useState(false);
  const [filter, setFilter] = useState<"all" | "favorites" | "recent">("all");
  const [group, setGroup] = useState("");
  const [aliases, setAliases] = useState<AliasChoice[]>([]);
  const p = connectionProfile(draft);
  const valid = validProfile(p);
  const conflict = saved.some(row => row.name === p.name && row.name !== editing);
  const groups = [...new Set(saved.flatMap(row => row.group ? [row.group] : []))];
  const rows = visibleProfiles(saved, filter, group);
  const kind = p.kind ?? "jump";
  const source = p.sshAlias ? "config" : p.keyPath !== undefined ? "key" : "password";

  function showList() {
    setSaved(profiles());
    setGroup("");
    setFilter("all");
    setError(false);
    setRemove(null);
    setPage("list");
  }
  function edit(row?: RemoteProfile) {
    setDraft(row ?? blankRemote());
    setEditing(row?.name ?? null);
    setRemove(null);
    setPage("edit");
    setError(false);
  }
  function save(next: RemoteProfile[]) {
    try {
      saveProfiles(next);
      setSaved(next);
      setRemove(null);
      setError(false);
      return true;
    } catch { setError(true); return false; }
  }
  async function start(row: RemoteProfile) {
    if (busy || !validProfile(row)) return;
    setBusy(true);
    try {
      const result = connect(row);
      if (result && !await result) setError(true);
      else setPage(null);
    } catch { setError(true); }
    finally { setBusy(false); }
  }
  async function chooseAlias() {
    if (page === "list") edit();
    setPage("import");
    setAliases([]);
    setError(false);
    setBusy(true);
    try { setAliases(await loadAliases()); }
    catch { setError(true); }
    finally { setBusy(false); }
  }
  async function pickKey() {
    try {
      const keyPath = await invoke<string | null>("remote_terminal_pick_key");
      if (keyPath) setDraft(prev => ({ ...prev, keyPath }));
    } catch { setError(true); }
  }
  function switchKind(next: "ssh" | "jump") {
    if (kind === next) return;
    const port = draft.sshAlias || draft.port !== (kind === "ssh" ? 22 : 2222)
      ? draft.port : next === "ssh" ? 22 : 2222;
    setDraft({ ...draft, kind: next, port, legacyHostKey: false });
  }
  function useManual(key: boolean) {
    setDraft({ ...draft, sshAlias: undefined, keyPath: key ? draft.keyPath ?? "" : undefined,
      host: draft.sshAlias ? "" : draft.host, port: draft.port || (kind === "ssh" ? 22 : 2222) });
  }
  if (!isDesktopHost()) return null;
  const importButton = <button type="button" className="btn btn--ghost" disabled={busy}
    onClick={() => void chooseAlias()}>{tr("settings.cliSessionsImport")} · SSH Config / {tr("sidebar.projects")}</button>;
  return <>
    <button type="button" className="jump-open" onClick={() => {
      const list = profiles();
      showList();
      if (!list.length) edit();
    }}>{tr("remote.title")}</button>
    <GlassModal wrapBody open={!!page} title={tr("remote.title")} closeLabel={tr("common.close")} size="md" onClose={() => setPage(null)}
      footer={page === "list" ? <>
        {importButton}
        <button type="button" className="btn btn--primary" onClick={() => edit()}>{tr("jump.new")}</button>
      </> : page === "import" ? (
        <button type="button" className="btn btn--ghost" onClick={() => setPage("edit")}>{tr("common.cancel")}</button>
      ) : <>
        {!!saved.length && <button type="button" className="btn btn--ghost" onClick={showList}>{tr("common.cancel")}</button>}
        <button type="button" className="btn btn--ghost" disabled={!valid || conflict || busy} onClick={() => {
          if (save([p, ...saved.filter(row => row.name !== editing)])) showList();
        }}>{tr("common.save")}</button>
        <button type="button" className="btn btn--primary" disabled={!valid || busy}
          onClick={() => void start(p)}>{tr("settings.netProbe.target.connect")}</button>
      </>}>
      <div className="jump-form">
        {page === "list" && <>
          <div className="remote-options">
            {(["all", "favorites", "recent"] as const).map(f =>
              <button type="button" key={f} aria-pressed={filter === f} onClick={() => setFilter(f)}>
                {tr(f === "all" ? "mcpModal.filter.all" : f === "favorites" ? "settings.wallpaperSource.library.favorites" : "tray.recent")}
              </button>)}
          </div>
          {!!groups.length && <div className="remote-options">
            {groups.map(g => <button type="button" key={g} aria-pressed={group === g}
              onClick={() => setGroup(group === g ? "" : g)}>{g}</button>)}
          </div>}
          {!rows.length && <p className="rp-modal-copy">{tr("remote.empty")}</p>}
          {rows.map(row => <div key={row.name} className="remote-card">
            <div className="jump-row">
              <strong>{row.name}</strong>
              <span>{[row.kind === "ssh" ? "SSH" : "JumpServer", row.group].filter(Boolean).join(" · ")}</span>
            </div>
            <div className="jump-row">
              <span className="remote-endpoint">{address(row)}</span>
              <button type="button" className="btn btn--ghost" aria-pressed={!!row.favorite}
                aria-label={tr(row.favorite ? "settings.wallpaperSource.library.unfavorite" : "settings.wallpaperSource.library.favorite")}
                onClick={() => save(saved.map(item => item === row ? { ...item, favorite: !row.favorite } : item))}>
                {row.favorite ? "★" : "☆"}
              </button>
            </div>
            <div className="jump-row">
              {!!row.lastUsed && <time>{new Date(row.lastUsed).toLocaleString(locale)}</time>}
              {remove === row.name ? <>
                <button type="button" className="btn btn--ghost" onClick={() => setRemove(null)}>{tr("common.cancel")}</button>
                <button type="button" className="btn btn--ghost" onClick={() => {
                  if (save(saved.filter(item => item !== row))) showList();
                }}>{tr("common.confirm")}</button>
              </> : <>
                <button type="button" className="btn btn--ghost" onClick={() => setRemove(row.name)}>{tr("ext.mcp.remove")}</button>
                <button type="button" className="btn btn--ghost" onClick={() => edit(row)}>{tr("message.edit")}</button>
                <button type="button" className="btn btn--primary" disabled={busy}
                  onClick={() => void start(row)}>{tr("settings.netProbe.target.connect")}</button>
              </>}
            </div>
          </div>)}
        </>}
        {page === "import" && <>
          {busy ? "…" : !aliases.length && tr("remote.empty")}
          {aliases.map((entry, i) => <button type="button" className="btn btn--ghost remote-import"
            key={i} onClick={() => {
              setDraft({ kind: "ssh", name: entry.name, sshAlias: entry.alias, host: entry.alias, user: "", port: 0 });
              setEditing(null);
              setPage("edit");
            }}>
            {entry.project ? tr("sidebar.projects") : "SSH Config"} · {entry.name} · {entry.detail}
          </button>)}
        </>}
        {page === "edit" && <>
          <div className="remote-options">
            <button type="button" aria-pressed={kind === "ssh"} onClick={() => switchKind("ssh")}>SSH</button>
            <button type="button" aria-pressed={kind === "jump"} onClick={() => switchKind("jump")}>JumpServer</button>
          </div>
          <label>{tr("ext.mcp.name")}<input maxLength={64} value={draft.name} onChange={e => setDraft({ ...draft, name: e.target.value })}/></label>
          {conflict && <p role="alert">{tr("jump.duplicate")}</p>}
          <label>{tr("remote.group")}<input maxLength={40} value={draft.group ?? ""} onChange={e => setDraft({ ...draft, group: e.target.value })}/></label>
          <div className="remote-options">
            <button type="button" aria-pressed={source === "password"} onClick={() => useManual(false)}>{tr("account.machinePassword")}</button>
            <button type="button" aria-pressed={source === "key"} onClick={() => useManual(true)}>{tr("remote.key")}</button>
            {importButton}
          </div>
          {p.sshAlias ? <strong>{address(p)}</strong> : <>
            <label>{tr(kind === "jump" ? "jump.host" : "remote.host")}<input autoComplete="off" value={draft.host}
              onChange={e => setDraft({ ...draft, legacyHostKey: false, host: e.target.value })}/></label>
            <label>{tr("settings.remoteIm.field.port")}<input inputMode="numeric" value={draft.port || ""}
              onChange={e => setDraft({ ...draft, legacyHostKey: false, port: Number(e.target.value.replace(/\D/g, "").slice(0, 5)) })}/></label>
            <label>{tr("jump.user")}<input autoComplete="off" value={draft.user}
              onChange={e => setDraft({ ...draft, user: e.target.value })}/></label>
            {source === "key" && <div className="jump-row">
              <label className="remote-endpoint">{tr("remote.key")}<input value={draft.keyPath || ""} autoComplete="off"
                onChange={e => setDraft({ ...draft, keyPath: e.target.value })}/></label>
              <button type="button" className="btn btn--ghost" onClick={() => void pickKey()}>{tr("settings.agentProfilePathBrowse")}</button>
            </div>}
          </>}
          <UiCheck checked={p.legacyHostKey === true}
            onChange={legacyHostKey => setDraft({ ...draft, legacyHostKey })} label={tr("jump.legacyHostKey")} />
          {p.legacyHostKey && <p className="rp-modal-copy">{tr("jump.legacyWarning")}</p>}
          <p className="rp-modal-copy">{tr(kind === "jump" ? "jump.login" : "remote.login")}</p>
        </>}
        {error && <p role="alert">{tr("jump.unavailable")}</p>}
      </div>
    </GlassModal>
  </>;
}
