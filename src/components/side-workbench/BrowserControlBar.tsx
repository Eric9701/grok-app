import { useEffect, useMemo, useState } from "react";
import { UiCheck } from "@/components/settings/shared";
import { GlassModal } from "@/components/GlassModal";
import { createT, type Locale, type MessageKey } from "@/i18n";
import type { BrowserApproval, BrowserGrantMode } from "@/lib/api/browserAutomation";
import { browserErrorKey } from "@/lib/browserAutomation";
import type { BrowserActivityItem } from "@/hooks/useBrowserAutomation";

export type BrowserControlBarProps = {
  locale: Locale | string;
  enabled: boolean;
  platformOk: boolean;
  nodeOk: boolean;
  reasonKey: string;
  mode: string;
  sessionTitle?: string | null;
  origin: string | null;
  windowId?: string;
  checkingPage: boolean;
  sessionId: string | null;
  generation?: number;
  ensureBrowserSession?: (expectedId: string | null) => Promise<string | null>;
  projectPath?: string | null;
  approval?: BrowserApproval | null;
  activity: BrowserActivityItem[];
  error: string | null;
  busy: boolean;
  canPause: boolean;
  canResume: boolean;
  canTakeover: boolean;
  canGrant: boolean;
  canInteract: boolean;
  canRemember: boolean;
  onGrant: (mode: BrowserGrantMode, remember: boolean) => void;
  onPause: () => void;
  onResume: () => void;
  onTakeover: () => void;
  onStop: () => void;
  onDecide: (allow: boolean) => void;
};

export function modeKey(mode: string): MessageKey {
  switch (mode) {
    case "readOnly":
      return "side.browser.automation.readOnly";
    case "trusted":
      return "side.browser.automation.trusted";
    case "interactive":
      return "side.browser.automation.interactive";
    case "paused":
      return "side.browser.automation.paused";
    case "confirming":
      return "side.browser.automation.confirming";
    default:
      return "side.browser.automation.browseOnly";
  }
}

function toolKey(tool: string): MessageKey {
  const key = `side.browser.automation.tool.${tool}` as MessageKey;
  return key;
}

function phaseKey(phase: string): MessageKey {
  const key = `side.browser.automation.phase.${phase}` as MessageKey;
  return key;
}

export function BrowserControlBar({
  locale,
  enabled,
  platformOk,
  nodeOk,
  reasonKey,
  mode,
  sessionTitle,
  origin,
  windowId,
  checkingPage,
  sessionId,
  generation,
  ensureBrowserSession,
  projectPath,
  approval,
  activity,
  error,
  busy,
  canPause,
  canResume,
  canTakeover,
  canGrant,
  canInteract,
  canRemember,
  onGrant,
  onPause,
  onResume,
  onTakeover,
  onStop,
  onDecide,
}: BrowserControlBarProps) {
  const tr = useMemo(() => createT(locale as Locale), [locale]);
  const [followWindows, setFollowWindows] = useState(false);
  const [followPopups, setFollowPopups] = useState(false);
  const [remember, setRemember] = useState(false);
  const ready = enabled && platformOk && nodeOk && !checkingPage && !!origin;
  const showAllow = ready && canGrant && (!!sessionId || !!ensureBrowserSession) &&
    (mode === "manual" || ((mode === "readOnly" || mode === "interactive") && canInteract) || !mode);

  // A draft acquires a session ID before its connection is ready. Keep the
  // request across the resulting reattach, then pin the dialog to the new view.
  const [request, setRequest] = useState<{
    origin: string;
    from: string | null;
    connected?: string | null;
  } | null>(null);
  const [failed, setFailed] = useState(false);
  const [dialog, setDialog] = useState<string | null>(null);
  const target = sessionId && showAllow ? JSON.stringify([sessionId, origin, generation]) : null;
  const grantOpen = !!target && dialog === target;

  useEffect(() => {
    if (dialog && dialog !== target) setDialog(null);
    if (!request) return;
    if (!enabled || !platformOk || !nodeOk || (error && checkingPage) ||
        (request.from && request.from !== sessionId) ||
        (request.connected && sessionId && request.connected !== sessionId) ||
        (!checkingPage && (!showAllow || origin !== request.origin))) {
      setRequest(null);
    } else if (request.connected === null) {
      setRequest(null);
      setFailed(true);
    } else if (target && request.connected === sessionId) {
      setDialog(target);
      setRequest(null);
    }
  }, [request, dialog, target, enabled, platformOk, nodeOk, error, checkingPage, showAllow, origin, sessionId]);

  const openGrant = async () => {
    if (!origin || !showAllow || request || busy) return;
    setRemember(false);
    setFollowPopups(false);
    setFollowWindows(false);
    setFailed(false);
    if (!ensureBrowserSession) {
      setDialog(target);
      return;
    }
    const pending = { origin, from: sessionId };
    setRequest(pending);
    const connected = await ensureBrowserSession(sessionId).catch(() => null);
    setRequest((current) => current === pending ? { ...pending, connected } : current);
  };

  useEffect(() => {
    if (!enabled || !approval || busy) return;
    const reject = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing) return;
      event.preventDefault();
      onDecide(false);
    };
    window.addEventListener("keydown", reject);
    return () => window.removeEventListener("keydown", reject);
  }, [approval, busy, enabled, onDecide]);

  if (!enabled) return null;
  const enter = approval?.enterText !== undefined;
  const promptTitle = tr(enter
    ? (approval?.terminal ? "side.browser.automation.broadcastEnter" : "side.browser.automation.confirmEnter")
    : "side.browser.automation.approvalTitle");
  const errorText = error ? tr(browserErrorKey(error)) : "";

  return (
    <div className="sw-ba" data-testid="side-browser-automation" data-mode={mode || "manual"}>
      <div className="sw-ba__row">
        <div className="sw-ba__mode">
          {tr(modeKey(mode))}
          {mode !== "manual" && sessionTitle ? <bdi> · {sessionTitle}</bdi> : null}
        </div>
        {showAllow || request ? (
          <button
            type="button"
            className="chrome-btn sw-ba__btn"
            disabled={busy || !!request}
            data-testid="side-browser-automation-allow"
            onClick={() => void openGrant()}
          >
            {request ? tr("main.connecting") : tr("side.browser.automation.allow")}
          </button>
        ) : null}
        {canPause ? (
          <button type="button" className="chrome-btn sw-ba__btn" disabled={busy} onClick={onPause}>
            {tr("side.browser.automation.pause")}
          </button>
        ) : null}
        {canResume ? (
          <button type="button" className="chrome-btn sw-ba__btn" disabled={busy} onClick={onResume}>
            {tr("side.browser.automation.resume")}
          </button>
        ) : null}
        {canTakeover ? (
          <button
            type="button"
            className="chrome-btn sw-ba__btn"
            disabled={busy}
            onClick={onTakeover}
          >
            {tr("side.browser.automation.takeover")}
          </button>
        ) : null}
        {canTakeover && sessionId ? (
          <button
            type="button"
            className="chrome-btn sw-ba__btn"
            disabled={busy}
            data-testid="side-browser-automation-stop"
            onClick={onStop}
          >
            {tr("side.browser.automation.stop")}
          </button>
        ) : null}
      </div>
      {!origin && !checkingPage && !error && platformOk && nodeOk ? (
        <p className="sw-ba__note" data-testid="side-browser-automation-ineligible">
          {tr("side.browser.automation.ineligible")}
        </p>
      ) : null}
      {failed && !error && (
        <p role="status" className="sw-ba__note">{tr("error.deck.connect.problem")}</p>
      )}
      {origin && !sessionId && !ensureBrowserSession ? (
        <p className="sw-ba__note">{tr("side.browser.automation.noSession")}</p>
      ) : null}
      {!platformOk || !nodeOk ? (
        <p className="sw-ba__note">{tr(reasonKey as MessageKey)}</p>
      ) : null}
      {errorText ? (
        <p className="sw-ba__note" role="status">
          {errorText}
        </p>
      ) : null}
      {/* Never cover or resize the native page between approval and dispatch. */}
      {approval ? (
        <div className="sw-ba__approval" role="group" aria-label={promptTitle}>
          <div className="sw-ba__target" role="status" aria-atomic="true" key={approval.approvalId}>
            <strong>{promptTitle}</strong>{" "}
            {enter && <code className="sw-ba__enter-text" dir="ltr">{approval.enterText}</code>}
            {!enter && <bdi>{approval.role} · {approval.name}</bdi>}
            <div dir="ltr">
              {enter && <><bdi>{approval.viewId} · {approval.name}</bdi>{" · "}</>}
              {approval.origin}
            </div>
          </div>
          <button
            type="button"
            className="btn btn--ghost btn--sm"
            disabled={busy}
            onClick={() => onDecide(false)}
          >
            {tr("side.browser.automation.reject")}
          </button>
          <button
            type="button"
            className="btn btn--solid btn--sm"
            data-testid="side-browser-automation-approve"
            disabled={busy}
            onClick={() => onDecide(true)}
          >
            {tr(enter ? "side.browser.automation.tool.browser_press" : "side.browser.automation.approve")}
          </button>
        </div>
      ) : activity.length || mode === "interactive" || mode === "trusted" || mode === "confirming" ? (
        <ul className="sw-ba__log" aria-label={tr("side.browser.automation.activity")}>
          {activity.slice().reverse().map((item) => (
            <li key={item.seq}>
              {tr(phaseKey(item.phase))} · {tr(toolKey(item.tool))}
              {item.error ? ` · ${tr(browserErrorKey(item.error))}` : ""}
            </li>
          ))}
          {!activity.length && <li>{origin}</li>}
        </ul>
      ) : null}
      <GlassModal
        open={grantOpen}
        onClose={() => setDialog(null)}
        title={tr("side.browser.automation.grantTitle")}
        size="md"
        closeLabel={tr("common.close")}
        footer={
          <>
            <button type="button" className="btn btn--ghost" onClick={() => setDialog(null)}>
              {tr("side.browser.automation.grantCancel")}
            </button>
            <button
              type="button"
              className="btn btn--ghost"
              data-testid="side-browser-automation-grant-read"
              onClick={() => {
                setDialog(null);
                onGrant("read", canRemember && remember);
              }}
            >
              {tr("side.browser.automation.grantRead")}
            </button>
            {canInteract && (
              <button
                type="button"
                className="btn btn--solid"
                data-testid="side-browser-automation-grant-interact"
                onClick={() => {
                  setDialog(null);
                  onGrant("interact", canRemember && remember);
                }}
              >
                {tr("side.browser.automation.grantInteract")}
              </button>
            )}
          </>
        }
      >
        <p className="rp-modal-copy">
          {canInteract && <strong>{tr("side.browser.automation.grantInteract")} · </strong>}
          {tr("side.browser.automation.modelNotice")}
        </p>
        <p className="rp-modal-copy">
          {tr("side.browser.automation.grantProject")}: {projectPath || sessionId}
        </p>
        <p className="rp-modal-copy">
          {tr("side.browser.automation.grantSession")}: {sessionTitle || sessionId}
        </p>
        <p className="rp-modal-copy">
          {tr("side.browser.automation.grantOrigin")}: {origin}{windowId ? <bdi> · {windowId}</bdi> : null}
        </p>
        {canRemember && (
          <UiCheck
            checked={remember}
            onChange={setRemember}
            label={tr("side.browser.automation.remember")}
          />
        )}
        {canInteract && (
          <div className="sw-ba__trust">
            <p className="rp-modal-copy">{tr("side.browser.automation.trustNotice")}</p>
            <UiCheck
              checked={followWindows}
              onChange={setFollowWindows}
              label={tr("side.browser.automation.followWindows")}
            />
            <UiCheck
              checked={followPopups}
              onChange={setFollowPopups}
              label={tr("side.browser.automation.followPopups")}
            />
            <button
              type="button"
              className="btn btn--ghost"
              data-testid="side-browser-automation-grant-trusted"
              disabled={busy}
              onClick={() => {
                setDialog(null);
                const grantMode = followWindows
                  ? (followPopups ? "trustedAll" : "trustedWindows")
                  : (followPopups ? "trustedPopups" : "trusted");
                onGrant(grantMode, canRemember && remember);
              }}
            >
              {tr("side.browser.automation.trusted")}
            </button>
          </div>
        )}
      </GlassModal>
    </div>
  );
}
