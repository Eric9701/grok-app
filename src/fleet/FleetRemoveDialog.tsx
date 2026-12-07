import { useState } from "react";
import { GlassModal } from "@/components/GlassModal";
import type { MessageKey } from "@/i18n";
import * as api from "@/lib/api";
import { noteFleetMachineRemoved } from "./fleetMachineEvents";

type TFn = (
  key: MessageKey,
  vars?: Record<string, string | number | null | undefined>,
) => string;

export function FleetRemoveDialog({
  tr,
  agentId,
  onClose,
}: {
  tr: TFn;
  agentId: string | null;
  onClose: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const close = () => {
    if (busy) return;
    setError("");
    onClose();
  };

  const confirm = async () => {
    if (!agentId || busy) return;
    setBusy(true);
    setError("");
    try {
      await api.fleetMachineRemove(agentId);
      noteFleetMachineRemoved(agentId);
      setBusy(false);
      onClose();
    } catch {
      setError(tr("fleet.removeFailed"));
      setBusy(false);
    }
  };

  return (
    <GlassModal
      open={agentId !== null}
      onClose={close}
      title={tr("fleet.removeTitle")}
      size="sm"
      closeLabel={tr("fleet.cancel")}
      footer={
        <>
          <button type="button" className="btn btn--ghost" onClick={close} disabled={busy}>
            {tr("fleet.cancel")}
          </button>
          <button type="button" className="btn btn--danger" onClick={() => void confirm()} disabled={busy}>
            {tr("fleet.removeConfirm")}
          </button>
        </>
      }
    >
      <p>{agentId ? tr("fleet.removeBody", { agent: agentId }) : null}</p>
      {error ? (
        <p className="fleet-page__error" role="alert">
          {error}
        </p>
      ) : null}
    </GlassModal>
  );
}
