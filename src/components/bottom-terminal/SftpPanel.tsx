import { useCallback, useEffect, useRef, useState } from "react";
import { GlassModal } from "@/components/GlassModal";
import { invoke } from "@/lib/api/host";
import { createT, type Locale, type MessageKey } from "@/i18n";
import "./sftp.css";

type Item = { name: string; dir: boolean; path?: string; size: number };
type Folder = { dir: string; parent?: string; entries: Item[]; truncated?: boolean };
type Op = {
  action: "upload" | "download" | "mkdir" | "delete" | "rename" | "list" | "stat";
  dir: string;
  name: string;
  newName?: string;
};
type Proposal = Op & { jobId: string; auto: boolean; shareId: string };
type Mode = "read" | "relaxed" | "confirm";
type Panel = {
  auth?: { id: string; text: string };
  shares: { asset: string; dir: string; mode: Mode; shareId: string }[];
  eligible: boolean;
  progress?: { bytes: number; total: number; verify: boolean };
  pending?: Proposal;
  batch?: Proposal[];
};
type Plan = { op: Op; local: string; jobId?: string; auto?: boolean };
type Log = { plan: Plan; error?: string; hash?: string; time: number };
type Props = {
  sid: string;
  chat: string;
  locale: Locale | string;
  gateway: string;
  open: boolean;
  onClose: () => void;
  onBadge: (badge: string) => void;
};
const actions = {
  upload: "sftp.upload",
  download: "sftp.download",
  mkdir: "sftp.mkdir",
  delete: "prov.delete",
  rename: "session.rename",
  list: "resources.files",
  stat: "settings.leader.info",
} satisfies Record<Op["action"], MessageKey>;
const modes = {
  read: "side.browser.automation.readOnly",
  confirm: "jump.strict",
  relaxed: "jump.relaxed",
} satisfies Record<Mode, MessageKey>;
const empty: Panel = { shares: [], eligible: false };
const join = (dir: string, name: string) => dir.replace(/\/+$/, "") + "/" + name;
const up = (dir: string) => dir.replace(/\/[^/]+\/?$/, "") || "/";
function size(n: number) {
  const i = Math.min(4, Math.floor(Math.log2(Math.max(1, n)) / 10));
  return (n / 1024 ** i).toFixed(i ? 1 : 0) + " " + ["B", "KiB", "MiB", "GiB", "TiB"][i];
}
function sorted(folder: Folder) {
  return [...folder.entries].sort((a, b) => Number(b.dir) - Number(a.dir) || a.name.localeCompare(b.name));
}

export function SftpPanel({ sid, chat, locale, gateway, open, onClose, onBadge }: Props) {
  const tr = createT(locale as Locale);
  const [link, setLink] = useState("");
  const current = useRef("");
  const [panel, setPanel] = useState<Panel>(empty);
  const [secret, setSecret] = useState("");
  const [local, setLocal] = useState<Folder>();
  const [remote, setRemote] = useState<Folder>();
  const [left, setLeft] = useState<string[]>([]);
  const [right, setRight] = useState<string[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [connected, setConnected] = useState(false);
  const [edit, setEdit] = useState<"mkdir" | "rename">();
  const [name, setName] = useState("");
  const [review, setReview] = useState<Plan[]>([]);
  const [overwrite, setOverwrite] = useState(false);
  const [logs, setLogs] = useState<Log[]>([]);
  const [sharing, setSharing] = useState(false);
  const [asset, setAsset] = useState("");
  const [running, setRunning] = useState<Plan>();
  const [remaining, setRemaining] = useState(0);
  const start = useRef(0);
  const stop = useRef(false);
  const lock = useRef(false);
  const rpc = useCallback(
    <T,>(action: string, params: object = {}, linkId = current.current) =>
      invoke<T>("terminal_files", {
        request: { sid, chat, linkId, action, ...params },
      }),
    [sid, chat],
  );
  const closeLink = useCallback(() => {
    const id = current.current;
    current.current = "";
    if (id) void rpc("close", {}, id).catch(() => {});
  }, [rpc]);
  useEffect(() => closeLink, [closeLink]);
  useEffect(() => {
    if (!link) return;
    let timer: number;
    let disposed = false;
    const poll = async () => {
      try {
        const p = await rpc<Panel>("poll", {}, link);
        if (!disposed && link === current.current) setPanel(p);
      } catch {
        if (!disposed && link === current.current && !lock.current) setError("SFTP_CONNECT");
      }
      if (!disposed) timer = window.setTimeout(poll, 500);
    };
    void poll();
    return () => {
      disposed = true;
      window.clearTimeout(timer);
    };
  }, [link, rpc]);
  const pending = panel.pending;
  const batch = panel.batch ?? [];
  const target = panel.shares.find((s) => s.shareId === pending?.shareId)?.asset;
  useEffect(() => {
    onBadge(
      panel.auth || (pending && !pending.auto)
        ? "pending"
        : panel.shares.length
          ? "shared"
          : link
            ? "connected"
            : "",
    );
  }, [link, panel.auth?.id, pending?.jobId, panel.shares.length, onBadge]);
  useEffect(() => {
    setSecret("");
  }, [panel.auth?.id, open]);
  useEffect(() => {
    if (review[0]?.jobId && review[0].jobId !== pending?.jobId) {
      setReview([]);
      setOverwrite(false);
    }
  }, [pending?.jobId, review]);
  function disconnect() {
    stop.current = true;
    closeLink();
    setPanel(empty);
    setConnected(false);
    setLink("");
    setSecret("");
    setLocal(undefined);
    setRemote(undefined);
    setLeft([]);
    setRight([]);
    setSharing(false);
    setError("");
    setEdit(undefined);
    setReview([]);
    setOverwrite(false);
  }
  async function guard(work: () => Promise<void>) {
    if (lock.current) return;
    lock.current = true;
    setBusy(true);
    setError("");
    try {
      await work();
    } catch (e) {
      if (current.current) setError(String(e));
    } finally {
      lock.current = false;
      setBusy(false);
    }
  }
  async function browse(dir: string, isLocal = false) {
    const id = current.current;
    const folder = await (isLocal
      ? rpc<Folder>("local", { local: dir })
      : rpc<Folder>("run", { op: { dir, action: "list" } }));
    if (id !== current.current) return;
    if (isLocal) {
      setLocal(folder);
      setLeft([]);
    } else {
      setRemote(folder);
      setRight([]);
    }
    setEdit(undefined);
    if (!isLocal) setAsset("");
  }
  async function connect() {
    const id = crypto.randomUUID();
    current.current = id;
    setLink(id);
    setPanel(empty);
    try {
      const result = await rpc<{ dir: string }>("open");
      if (current.current !== id) return;
      setConnected(true);
      await Promise.all([browse("", true), browse(result.dir)]);
    } catch (e) {
      if (current.current === id) {
        disconnect();
        setError(String(e));
      }
    }
  }
  async function answer() {
    const id = panel.auth?.id;
    if (!id || !secret) return;
    setSecret("");
    await rpc("answer", { id, value: secret }).catch((e) => setError(String(e)));
  }
  function preview(plans: Plan[]) {
    if (!plans.length || busy) return;
    setEdit(undefined);
    setSharing(false);
    setOverwrite(false);
    setError("");
    setReview(plans);
  }
  async function run(plans: Plan[], replace = false) {
    await guard(async () => {
      const id = current.current;
      stop.current = false;
      setReview([]);
      setOverwrite(false);
      try {
        for (const [i, plan] of plans.entries()) {
          if (stop.current || id !== current.current) break;
          setRemaining(plans.length - i);
          setRunning(plan);
          start.current = Date.now();
          const row: Log = { plan, time: start.current };
          try {
            const { op, jobId, local: folder, auto } = plan;
            const result = await rpc<{ sha256?: string }>(jobId ? (auto ? "auto" : "approve") : "run", {
              op: { action: op.action, dir: op.dir, name: op.name, newName: op.newName },
              id: jobId,
              local: folder,
              overwrite: replace,
            });
            row.hash = result.sha256;
          } catch (e) {
            row.error = String(e);
            setError(row.error);
          }
          if (id !== current.current) break;
          if (!plan.auto) setLogs((old) => [row, ...old].slice(0, 100));
          if (plan.jobId)
            setPanel((prev) => (prev.pending?.jobId === plan.jobId ? { ...prev, pending: undefined } : prev));
        }
        if (id === current.current && !plans[0]?.auto) {
          if (remote) await browse(remote.dir);
          if (local) await browse(local.dir, true);
        }
      } finally {
        setRunning(undefined);
        setRemaining(0);
      }
    });
  }
  useEffect(() => {
    if (pending?.auto && !busy && !review.length)
      void run([{ op: pending, jobId: pending.jobId, auto: true, local: "" }]);
  }, [pending?.jobId, busy, review.length]);
  const manual = (action: Op["action"], names: string[]) =>
    preview(
      names.map((n) => ({
        op: { action, dir: remote!.dir, name: n },
        local: local!.dir,
      })),
    );
  useEffect(() => {
    if (!open || !remote) return;
    const drop = (e: Event) => {
      if (busy || review.length) return;
      const paths = (e as CustomEvent<string[]>).detail;
      preview(
        paths.flatMap((path) => {
          const i = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
          if (i < 0) return [];
          return [
            {
              op: { action: "upload" as const, name: path.slice(i + 1), dir: remote.dir },
              local: path.slice(0, i + 1),
            },
          ];
        }),
      );
    };
    document.addEventListener("atlas-sftp-drop", drop);
    return () => document.removeEventListener("atlas-sftp-drop", drop);
  }, [open, remote, busy, review.length]);
  const button = (label: string, click: () => void, disabled = false, primary = false) => (
    <button
      type="button"
      className={"btn " + (primary ? "btn--primary" : "btn--ghost")}
      disabled={disabled}
      onClick={click}
    >
      {label}
    </button>
  );
  function pane(folder: Folder, isLocal: boolean) {
    const selected = isLocal ? left : right;
    const select = isLocal ? setLeft : setRight;
    const parent = isLocal ? folder.parent : up(folder.dir);
    const choose = (item: Item) =>
      select((prev) => (prev.includes(item.name) ? prev.filter((n) => n !== item.name) : [...prev, item.name]));
    return (
      <section
        className="sftp-pane"
        onDragOver={(e) => e.preventDefault()}
        onDrop={(e) => {
          e.preventDefault();
          e.stopPropagation();
          const from = e.dataTransfer.getData("application/x-atlas-side");
          if (from === "local" && !isLocal) manual("upload", left);
          if (from === "remote" && isLocal) manual("download", right);
        }}
      >
        <div className="sftp-row">
          <strong>{tr(isLocal ? "common.local" : "composer.remote.pick")}</strong>
          {button(
            "↑",
            () => void guard(() => browse(parent!, isLocal)),
            busy || !parent || parent === folder.dir,
          )}
          {isLocal &&
            button(
              tr("ext.plugins.browseFolder"),
              () =>
                void guard(async () => {
                  const next = await rpc<string | null>("folder");
                  if (next) await browse(next, true);
                }),
              busy,
            )}
          {button(tr("ext.refresh"), () => void guard(() => browse(folder.dir, isLocal)), busy)}
        </div>
        <form
          key={folder.dir}
          onSubmit={(e) => {
            e.preventDefault();
            const next = String(new FormData(e.currentTarget).get("folder") || "");
            if (next && !busy) void guard(() => browse(next, isLocal));
          }}
        >
          <input
            className="sftp-path-input"
            name="folder"
            title={folder.dir}
            dir="ltr"
            aria-label={tr(isLocal ? "common.local" : "composer.remote.pick")}
            disabled={busy}
            defaultValue={folder.dir}
          />
        </form>
        <div className="sftp-items">
          {sorted(folder).map((item) => (
            <div
              className="sftp-entry"
              key={item.name}
              data-picked={selected.includes(item.name)}
              draggable={!busy && (isLocal || !item.dir)}
              onDragStart={(e) => {
                if (!selected.includes(item.name)) select([item.name]);
                e.dataTransfer.setData("application/x-atlas-side", isLocal ? "local" : "remote");
              }}
            >
              {(isLocal || !item.dir) && (
                <button
                  type="button"
                  role="checkbox"
                  aria-label={item.name}
                  aria-checked={selected.includes(item.name)}
                  disabled={busy}
                  onClick={() => choose(item)}
                >
                  {selected.includes(item.name) ? "☑" : "☐"}
                </button>
              )}
              <button
                type="button"
                disabled={busy}
                title={item.name}
                onClick={() =>
                  item.dir
                    ? void guard(() => browse(isLocal ? item.path! : join(folder.dir, item.name), isLocal))
                    : choose(item)
                }
              >
                {item.dir ? "▸ " : ""}
                {item.name}
              </button>
              {item.dir && !isLocal ? (
                <button
                  type="button"
                  aria-label={item.name}
                  aria-pressed={selected.includes(item.name)}
                  disabled={busy}
                  onClick={() => select(selected.includes(item.name) ? [] : [item.name])}
                >
                  {selected.includes(item.name) ? "☑" : "☐"}
                </button>
              ) : (
                <small>{item.dir ? "" : size(item.size)}</small>
              )}
            </div>
          ))}
          {!folder.entries.length && <div className="sftp-path">—</div>}
          {folder.truncated && <div role="alert">{tr("sftp.limit")}</div>}
        </div>
      </section>
    );
  }
  const progress = panel.progress;
  const canDownload = right.length > 0 && !remote?.entries.some((e) => e.dir && right.includes(e.name));
  const issue = (s: string) =>
    s === "EXISTS"
      ? tr("sftp.exists")
      : s === "SFTP_CONNECT"
        ? tr("sftp.connectFail")
        : s === "CANCELLED"
          ? tr("fleet.status.cancelled")
          : tr("activity.failed") + " · " + s;
  const describe = ({ op, local: base }: Plan) => {
    const path = join(op.dir, op.name);
    const localPath =
      base + (base.endsWith("/") || base.endsWith("\\") ? "" : base.includes("\\") ? "\\" : "/") + op.name;
    if (op.action === "upload") return localPath + " → " + path;
    if (op.action === "download") return path + " → " + localPath;
    if (op.action === "rename") return path + " → " + op.newName;
    return path;
  };
  const canApprove =
    pending?.action !== "upload" ||
    local?.entries.some((e) => !e.dir && e.name === pending.name && left.includes(e.name));
  const isTransfer = review.some((p) => ["upload", "download"].includes(p.op.action));
  return (
    <GlassModal
      open={open}
      wrapBody
      className="sftp-manager"
      size="lg"
      title={"SFTP · " + gateway}
      closeLabel={tr("common.close")}
      onClose={onClose}
      footer={
        <>
          {link && button(tr("settings.atlasRelayAgentDisconnect"), disconnect, !!running)}
          {button(tr("common.close"), onClose)}
        </>
      }
    >
      <div className="sftp-body" data-sftp-drop={!!remote}>
        {error && <div role="alert">{issue(error)}</div>}
        {!connected && (
          <div className="sftp-start">
            <p>{tr("sftp.login")}</p>
            {!link ? (
              button(tr("settings.netProbe.target.connect"), () => void guard(connect), busy, true)
            ) : panel.auth ? (
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  void answer();
                }}
                key={panel.auth.id}
              >
                <label>
                  {panel.auth.text}
                  <input
                    type="password"
                    autoComplete="off"
                    autoFocus
                    value={secret}
                    onChange={(e) => setSecret(e.target.value)}
                  />
                </label>
                {button(tr("common.confirm"), () => void answer(), !secret, true)}
              </form>
            ) : (
              <span role="status">{tr("settings.leader.infoLoading")}</span>
            )}
          </div>
        )}
        {connected && remote && local && (
          <>
            <div className="sftp-grid">
              {pane(local, true)}
              {pane(remote, false)}
            </div>
            <div className="sftp-row">
              {button(
                tr("sftp.upload") + " →",
                () => manual("upload", left),
                busy || !left.length || !!review.length,
                true,
              )}
              {button(
                "← " + tr("sftp.download"),
                () => manual("download", right),
                busy || !canDownload || !!review.length,
              )}
              {button(
                tr("sftp.mkdir"),
                () => {
                  setEdit("mkdir");
                  setName("");
                },
                busy || !!review.length,
              )}
              {button(
                tr("session.rename"),
                () => {
                  setEdit("rename");
                  setName(right[0]);
                },
                busy || right.length !== 1 || !!review.length,
              )}
              {button(
                tr("prov.delete"),
                () => manual("delete", right),
                busy || !right.length || !!review.length,
              )}
              {panel.eligible &&
                button(
                  "AI · " + tr("side.browser.automation.allow") + " (" + panel.shares.length + ")",
                  () => setSharing(!sharing),
                  busy || !!review.length,
                )}
            </div>
            {edit && (
              <form
                className="sftp-row"
                onSubmit={(e) => {
                  e.preventDefault();
                  if (!name.trim() || busy || (edit === "rename" && right.length !== 1)) return;
                  preview([
                    {
                      local: local.dir,
                      op: {
                        action: edit,
                        dir: remote.dir,
                        name: edit === "mkdir" ? name : right[0],
                        newName: edit === "rename" ? name : undefined,
                      },
                    },
                  ]);
                }}
              >
                <input
                  aria-label={tr("attach.detailsName")}
                  autoFocus
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                />
                <button className="btn btn--primary" disabled={!name.trim() || busy}>
                  {tr(actions[edit])}
                </button>
                {button(tr("common.cancel"), () => setEdit(undefined))}
              </form>
            )}
            {sharing && (
              <div className="sftp-box">
                <p>{tr("sftp.policy")}</p>
                <strong>{remote.dir}</strong>
                <label>
                  {tr("jump.asset")}
                  <input
                    autoComplete="off"
                    maxLength={128}
                    value={asset}
                    onChange={(e) => setAsset(e.target.value)}
                  />
                </label>
                <div className="sftp-row">
                  {(["read", "confirm", "relaxed"] as const).map((mode) => (
                    <span key={mode}>
                      {button(
                        tr(modes[mode]),
                        () =>
                          void guard(async () => {
                            await rpc("share", { op: { dir: remote.dir, name: asset.trim() }, value: mode });
                            setPanel(await rpc<Panel>("poll"));
                          }),
                        busy ||
                          !asset.trim() ||
                          panel.shares.length >= 8 ||
                          panel.shares.some((g) => g.dir === remote.dir),
                      )}
                    </span>
                  ))}
                </div>
              </div>
            )}
            {panel.shares.length > 0 && (
              <div className="sftp-row">
                <strong>AI</strong>
                {panel.shares.map((g) => (
                  <span key={g.shareId}>
                    {g.asset} · {g.dir} · {tr(modes[g.mode])}
                  </span>
                ))}
                {button(
                  tr("side.browser.automation.takeover"),
                  () =>
                    void rpc("revoke")
                      .then(() => setPanel(empty))
                      .catch((e) => setError(String(e))),
                )}
              </div>
            )}
            {!review.length && pending && !pending.auto && (
              <div className="sftp-box" key={pending.jobId}>
                <strong>
                  AI · {target} · {tr(actions[pending.action])} · {join(pending.dir, pending.name)}{" "}
                  {pending.newName && " → " + pending.newName}
                </strong>
                {!canApprove && <p>{tr("sftp.select")}</p>}
                <div className="sftp-row">
                  {button(
                    tr("side.browser.automation.reject"),
                    () =>
                      void guard(async () => {
                        await rpc("reject", { id: pending.jobId });
                        setPanel(await rpc<Panel>("poll"));
                      }),
                    busy,
                  )}
                  {batch.length > 1 &&
                    button(
                      tr("sftp.upload") + " × " + batch.length + "…",
                      () => preview(batch.map((op) => ({ op, jobId: op.jobId, local: local.dir }))),
                      busy || !canApprove,
                    )}
                  {button(
                    tr("common.confirm") + "…",
                    () => preview([{ op: pending, jobId: pending.jobId, local: local.dir }]),
                    busy || !canApprove,
                    true,
                  )}
                </div>
              </div>
            )}
            {review.length > 0 && (
              <div className="sftp-box">
                <b>
                  {review[0].jobId && "AI · "}
                  {tr(actions[review[0].op.action])} · {gateway}
                </b>
                <div className="sftp-review">
                  {review.map((plan, i) => (
                    <div key={i} dir="ltr">
                      {plan.jobId && panel.shares.find((g) => g.dir === plan.op.dir)?.asset + " · "}
                      {describe(plan)}
                    </div>
                  ))}
                </div>
                {isTransfer && (
                  <div className="sftp-row">
                    {button((overwrite ? "☑ " : "☐ ") + tr("ext.skills.editConflictOverwrite"), () =>
                      setOverwrite(!overwrite),
                    )}
                    <small>{tr("sftp.exists")}</small>
                  </div>
                )}
                <div className="sftp-row">
                  {button(tr("common.cancel"), () => setReview([]))}
                  {button(
                    tr(review[0].jobId ? "perm.allowOnce" : "common.confirm"),
                    () => void run(review, overwrite),
                    busy,
                    true,
                  )}
                </div>
              </div>
            )}
            {running && (
              <div className="sftp-box">
                <strong>
                  {running.op.name} · {remaining}
                </strong>
                <div className="sftp-row">
                  <progress value={progress?.bytes || 0} max={progress?.total || 1} />
                  {progress?.verify ? "SHA-256" : ""} {size(progress?.bytes || 0)} /{" "}
                  {size(progress?.total || 0)}
                  {" · " +
                    size(((progress?.bytes || 0) * 1000) / Math.max(1, Date.now() - start.current)) +
                    "/s"}
                  {button(tr("common.cancel"), () => {
                    stop.current = true;
                    void rpc("cancel").catch((e) => setError(String(e)));
                  })}
                </div>
              </div>
            )}
            {!!logs.length && (
              <div className="sftp-logs">
                {logs.map(({ plan, error: failure, hash, time }, i) => (
                  <div key={i}>
                    <small>
                      {new Date(time).toLocaleTimeString(locale)} · {tr(actions[plan.op.action])} ·{" "}
                    </small>
                    {describe(plan)} {failure ? issue(failure) : "✓"}
                    {hash && (
                      <div>
                        <code>SHA-256 {hash}</code>
                      </div>
                    )}
                    {failure &&
                      !plan.jobId &&
                      button(tr("ext.market.retry"), () => preview([plan]), busy || !!review.length)}
                  </div>
                ))}
              </div>
            )}
          </>
        )}
      </div>
    </GlassModal>
  );
}
