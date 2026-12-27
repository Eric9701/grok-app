import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { SftpPanel } from "./SftpPanel";
import { Channel } from "@tauri-apps/api/core";
import { address, rememberRemote } from "@/lib/remoteProfiles";
export { RemoteConnect as JumpConnect } from "./RemoteConnect";
import { GlassModal } from "@/components/GlassModal";
import { createT, type Locale, type MessageKey } from "@/i18n";
import { invoke } from "@/lib/api/host";
import type { TerminalPtySpawnResult } from "@/lib/api/system";
import type { JumpProfile } from "@/lib/bottomTerminal";
import { terminalPtyWrite } from "@/lib/api/system";

type Chunk = { data: string } | { code: number | null };
export async function spawnJump(profile: JumpProfile, chat: string, cols: number, rows: number, receive: (chunk: Chunk) => void) {
  const { host, user, port, legacyHostKey = false, keyPath, sshAlias } = profile;
  const stream = new Channel<Chunk>();
  stream.onmessage = receive;
  const result = await invoke<TerminalPtySpawnResult>("jump_terminal_spawn", {
    chat, profile: { host, user, port, legacyHostKey, keyPath, sshAlias }, cols, rows, stream,
  });
  rememberRemote(profile);
  return result;
}

type Local = { locale: Locale | string };
const labels = {
  read: "side.browser.automation.readOnly",
  confirm: "jump.strict",
  relaxed: "jump.relaxed",
  sent: "settings.remoteIm.notify.testOk",
  failed: "activity.failed",
  cancelled: "fleet.status.cancelled",
  pending: "changes.status.pending",
  approve: "plan.historyDecisionApproved",
  reject: "changes.rejectDone",
  expired: "jump.expired",
  revoke: "side.browser.automation.takeover",
} satisfies Record<string, MessageKey>;
type View = {
  grant: null | { mode: Mode; chat: string; asset: string;
    paused?: boolean;
    revision?: string;
    interaction?: "ready" | "editing" | "awaitPrompt" | "sensitive" | "verifyTarget";
    pending: null | {
    id: string; command: string; automatic?: boolean;
  } };
};
type Mode = "read" | "confirm" | "relaxed";
type RecordRow = {
  at: number;
  kind: keyof typeof labels;
  mode?: Mode;
  asset?: string;
  command?: string | null;
  automatic?: boolean;
};
// Monotonic per webview. Ignore stale poll/cleanup IPC after rapid switches.
let nextViewSeq = 0;
function control(sid: string, chat: string, viewSeq: number, action: string, asset?: string, requestId?: string) {
  return invoke<View | null>("jump_terminal_control", { request: { sid, chat, viewSeq, action, asset, requestId } });
}

export type TerminalShare = {
  asset?: string;
  mode?: Mode;
  pending: boolean;
  reviewId?: string;
  editing: boolean;
  fileBadge?: string;
};
export type ShareReporter = (tabId: string, share: TerminalShare | null) => void;
type JumpControlProps = Local & {
  sid: string;
  chat: string;
  profile: JumpProfile;
  tabId?: string;
  visible?: boolean;
  reviewId?: string;
  onShareChange?: ShareReporter;
};

export function JumpControl({
  locale, sid, chat, profile, tabId = sid, visible = true, reviewId, onShareChange,
}: JumpControlProps) {
  const tr = createT(locale as Locale);
  const [view, setView] = useState<View | null>(null);
  const [history, setHistory] = useState<RecordRow[]>([]);
  const [clear, setClear] = useState(false);
  const [fileBadge, setFileBadge] = useState("");
  const [dialog, setDialog] = useState<"files" | "grant" | "resume" | "history" | "review" | null>(null);
  const [asset, setAsset] = useState("");
  const [error, setError] = useState(false);
  const [busy, setBusy] = useState(false);
  const seq = useRef(0);
  const viewSeq = useRef(0);
  const resumeRevision = useRef<string | undefined>(undefined);
  const grant = view?.grant?.chat === chat ? view.grant : null;
  const blocked = grant?.interaction && grant.interaction !== "ready" ? grant.interaction : null;
  const pending = grant?.pending?.automatic ? null : grant?.pending;
  const gateway = address(profile);
  const editing = visible && (dialog === "files" || dialog === "grant" || dialog === "resume" || dialog === "history");
  const review = dialog === "review" ? pending?.id : undefined;
  // Only metadata goes to the tab strip. The command stays in this PTY's control.
  useLayoutEffect(() => {
    onShareChange?.(tabId, {
      asset: grant?.asset, mode: grant?.mode, pending: !!pending, reviewId: review, editing, fileBadge,
    });
  }, [onShareChange, tabId, grant?.asset, grant?.mode, pending?.id, review, editing, fileBadge]);
  useLayoutEffect(() => () => onShareChange?.(tabId, null), [onShareChange, tabId]);
  useEffect(() => {
    if (!visible) setDialog(prev => prev === "review" ? prev : null);
  }, [visible]);
  useLayoutEffect(() => {
    const activeSeq = ++nextViewSeq;
    viewSeq.current = activeSeq;
    let disposed = false;
    let timer: number;
    async function tick() {
      const id = ++seq.current;
      try {
        const next = await control(sid, chat, activeSeq, "status");
        if (disposed || id !== seq.current) return;
        const current = next?.grant;
        if (current?.chat === chat && current.mode === "relaxed" && current.pending?.automatic) {
          // The host rechecks the exact proposal and policy under the PTY write lock.
          // Neither command text nor an approval flag is accepted from MCP.
          await control(sid, chat, activeSeq, "auto", undefined, current.pending.id);
        }
        if (!disposed && id === seq.current) setView(next);
      } catch {
        // A missed poll does not revoke the host grant. Drop stale approval UI.
        if (!disposed && id === seq.current) setView(prev => prev?.grant
          ? { grant: { ...prev.grant, paused: true, pending: null } } : null);
      } finally {
        if (!disposed) timer = window.setTimeout(tick, 750);
      }
    }
    void tick();
    return () => {
      disposed = true;
      window.clearTimeout(timer);
      void control(sid, chat, ++nextViewSeq, "pause").catch(() => undefined);
    };
  }, [sid, chat]);
  useEffect(() => {
    if (pending && !editing) setDialog("review");
    else if (!pending) setDialog(prev => prev === "review" ? null : prev);
  }, [pending?.id, editing]);
  useEffect(() => {
    if (dialog === "resume" && (!blocked || grant?.paused || resumeRevision.current !== grant?.revision)) {
      setDialog(null);
    }
  }, [dialog, blocked, grant?.paused, grant?.revision]);
  async function act(action: string) {
    if (busy) return;
    setBusy(true);
    setError(false);
    ++seq.current;
    try {
      const next = await control(sid, chat, viewSeq.current, action, asset.trim(),
        action === "resume" ? resumeRevision.current : pending?.id);
      ++seq.current;
      if (next || action === "revoke") setView(next);
      else setView(prev => prev?.grant ? { ...prev, grant: { ...prev.grant, pending: null } } : prev);
      setDialog(null);
    } catch { setError(true); setDialog(null); }
    finally { setBusy(false); }
  }
  async function showHistory(reset = false) {
    try {
      const result = await invoke<{ history: RecordRow[] }>("jump_terminal_control", {
        request: { sid, chat, viewSeq: viewSeq.current, action: reset ? "clearHistory" : "history" },
      });
      setHistory(result.history);
      setClear(false);
      setDialog("history");
    } catch { setError(true); }
  }
  const validAsset = /^[a-z0-9._:@-]{1,128}$/i.test(asset.trim());
  return <div className="jump-bar">
    <span title={gateway}>{gateway}</span>
    {grant ? <>
      <button type="button" title={tr("message.edit")} disabled={busy || !!pending || !!blocked || grant.paused}
        onClick={() => { setAsset(grant.asset); setDialog("grant"); }}>
        <strong>{grant.asset} · {tr(labels[grant.mode])}</strong>
      </button>
      {grant.paused ? <span>{tr("side.browser.automation.paused")}</span> : blocked && (
        <button type="button" disabled={busy} onClick={() => {
          resumeRevision.current = grant.revision;
          setAsset(blocked === "verifyTarget" ? "" : grant.asset);
          setDialog("resume");
        }}>{tr(blocked === "verifyTarget" ? "jump.verify" : blocked === "sensitive" ? "jump.sensitive" : "jump.manual")}</button>
      )}
      <button type="button" disabled={busy} onClick={() => void act("revoke")}>{tr(labels.revoke)}</button>
      {pending && <button type="button" onClick={() => setDialog("review")}>{tr(labels.pending)}</button>}
    </> : <button type="button" onClick={() => { setAsset(""); setDialog("grant"); }}>{tr("side.browser.automation.allow")}</button>}
    <button type="button" onClick={() => setDialog("files")}>{tr("sftp.title")}
      {fileBadge === "pending" ? " · " + tr("changes.status.pending") : fileBadge === "shared" ? " · AI" : ""}
    </button>
    <SftpPanel sid={sid} chat={chat} locale={locale} gateway={profile.name+" · "+gateway}
      open={visible && dialog==="files"} onClose={()=>setDialog(null)} onBadge={setFileBadge}/>
    <button type="button" onClick={() => void terminalPtyWrite(sid, "\x03").catch(() => setError(true))}>Ctrl+C</button>
    <button type="button" onClick={() => void showHistory()}>{tr("jump.history")}</button>
    {error && <span role="alert">{tr("jump.unavailable")}</span>}
    <GlassModal wrapBody open={visible && dialog === "resume" && !!blocked && !grant?.paused}
      title={tr("jump.verify")} closeLabel={tr("common.close")} size="md" onClose={() => setDialog(null)}
      footer={<button type="button" className="btn btn--primary" disabled={!validAsset || busy}
        onClick={() => void act("resume")}>{tr("jump.verify")}</button>}>
      <div className="jump-form">
        <strong>{gateway} · {grant && tr(labels[grant.mode])}</strong>
        <p>{tr("jump.checkPrompt")}</p>
        <label>{tr("jump.asset")}<input value={asset} autoComplete="off" onChange={e => setAsset(e.target.value)} /></label>
      </div>
    </GlassModal>
    <GlassModal wrapBody open={visible && dialog === "grant"} title={tr("side.browser.automation.allow")} closeLabel={tr("common.close")} size="md" onClose={() => setDialog(null)}
      footer={<>{(["read","confirm","relaxed"] as const).map(mode => <button type="button" className="btn btn--ghost" key={mode} disabled={!chat || !validAsset || busy} onClick={() => void act(mode)}>{tr(labels[mode])}</button>)}</>}>
      <div className="jump-form">
        <strong>{gateway}</strong>
        <p>{tr("jump.share")}</p>
        <p>{tr("jump.multiShare")}</p>
        <p className="rp-modal-copy">{tr("jump.policy")}</p>
        <label>{tr("jump.asset")}<input value={asset} autoComplete="off" onChange={e => setAsset(e.target.value)}/></label>
        {!chat && <p>{tr("jump.unavailable")}</p>}
      </div>
    </GlassModal>
    <GlassModal wrapBody key={review} open={!!review && (!onShareChange || reviewId === review)} title={tr("jump.confirm")} closeLabel={tr("common.close")} size="md" onClose={() => setDialog(null)}
      footer={<>
        <button type="button" className="btn btn--ghost" disabled={busy} onClick={() => void act("reject")}>{tr("side.browser.automation.reject")}</button>
        <button type="button" className="btn btn--primary" disabled={busy || !pending} onClick={() => void act("approve")}>{tr("perm.allowOnce")}</button>
      </>}>
      <p><strong>{profile.name} · {grant?.asset}</strong></p>
      <p>{gateway}</p>
      <pre dir="ltr" className="jump-command">{pending?.command}</pre>
      <p>{tr("jump.review")}</p>
    </GlassModal>
    <GlassModal wrapBody open={visible && dialog === "history"} title={tr("jump.history")} closeLabel={tr("common.close")} size="md" onClose={() => setDialog(null)}
      footer={history.length ? <>
        {clear && <button type="button" className="btn btn--ghost" onClick={() => setClear(false)}>{tr("common.cancel")}</button>}
        <button type="button" className="btn btn--ghost" onClick={() => clear ? void showHistory(true) : setClear(true)}>
          {clear ? tr("common.confirm") : tr("automations.history.clear")}
        </button>
      </> : undefined}>
      <strong>{gateway}</strong>
      <p className="rp-modal-copy">{tr("jump.historyHint")}</p>
      {history.length ? [...history].reverse().map((e, i) => <div key={i} className="jump-history">
        <div className="jump-row">
          <span>{e.asset} · {tr(labels[e.kind])}{e.automatic ? " · " + tr("jump.auto") : ""}</span>
          <time>{new Date(e.at).toLocaleString(locale)}</time>
        </div>
        {e.mode && <small>{tr(labels[e.mode])}</small>}
        {e.command !== undefined && <pre dir="ltr" className="jump-command">{e.command ?? "••••••"}</pre>}
      </div>) : "—"}
    </GlassModal>
  </div>;
}
