import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createT, type Locale } from "@/i18n";
import * as api from "@/lib/api";
import type {
  FleetConversationTrace,
  FleetModel,
  FleetStatus,
  FleetTask,
  FleetTrace,
} from "@/lib/api/fleet";
import { FleetBoard } from "./FleetBoard";
import { FleetConversation } from "./FleetConversation";
import { subscribeFleetMachineRemoved } from "./fleetMachineEvents";
import {
  setFleetActiveConversation,
  subscribeFleetNav,
  takeFleetNav,
} from "./fleetSessionNav";
import { preferredAgent } from "./pickAgent";

export function FleetPage({ locale }: { locale: Locale }) {
  const tr = useMemo(() => createT(locale), [locale]);
  const [status, setStatus] = useState<FleetStatus | null>(null);
  const [tasks, setTasks] = useState<FleetTask[]>([]);
  const [trace, setTrace] = useState<FleetTrace | null>(null);
  const [openId, setOpenId] = useState<string | null>(null);
  const [agentId, setAgentId] = useState("local");
  const [agentTouched, setAgentTouched] = useState(false);
  const [cwd, setCwd] = useState("");
  const [prompt, setPrompt] = useState("");
  const [models, setModels] = useState<FleetModel[]>([]);
  const [modelId, setModelId] = useState("");
  const [modelsBusy, setModelsBusy] = useState(false);
  const [modelsError, setModelsError] = useState("");
  const modelTouched = useRef(false);
  const modelsGen = useRef(0);
  const alive = useRef(true);
  const [busy, setBusy] = useState(false);
  const [formError, setFormError] = useState("");
  const [chatAgent, setChatAgent] = useState<string | null>(null);
  const [chatTrace, setChatTrace] = useState<FleetConversationTrace | null>(null);
  const [chatDraftCwd, setChatDraftCwd] = useState("");
  const [chatPrompt, setChatPrompt] = useState("");
  const [chatError, setChatError] = useState("");
  const [chatBusy, setChatBusy] = useState(false);
  const [chatModels, setChatModels] = useState<FleetModel[]>([]);
  const [chatModelId, setChatModelId] = useState("");
  const [chatModelsBusy, setChatModelsBusy] = useState(false);
  const [chatModelsFromWorker, setChatModelsFromWorker] = useState(false);
  const chatModelTouched = useRef(false);

  const refresh = useCallback(async () => {
    if (!api.isTauri()) return;
    try {
      const [nextStatus, nextTasks] = await Promise.all([
        api.fleetStatus(),
        api.fleetTasks(),
      ]);
      setStatus(nextStatus);
      setTasks(nextTasks);
    } catch {
      /* keep the last snapshot */
    }
  }, []);

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  const loadModels = useCallback(async () => {
    if (!api.isTauri()) return;
    const mine = ++modelsGen.current;
    setModelsBusy(true);
    setModelsError("");
    try {
      const next = await api.fleetModels();
      if (!alive.current || mine !== modelsGen.current) return;
      setModels(next.models);
      setModelId((prev) => {
        const known = prev !== "" && next.models.some((model) => model.id === prev);
        if (modelTouched.current && (prev === "" || known)) return prev;
        if (
          next.currentModelId &&
          next.models.some((model) => model.id === next.currentModelId)
        ) {
          return next.currentModelId;
        }
        return "";
      });
    } catch (err) {
      if (!alive.current || mine !== modelsGen.current) return;
      const code = invokeError(err);
      setModelsError(
        code.includes("runtime_missing_executable")
          ? tr("fleet.cliMissing")
          : tr("fleet.modelRefreshFailed"),
      );
    } finally {
      if (alive.current && mine === modelsGen.current) setModelsBusy(false);
    }
  }, [tr]);

  useEffect(() => {
    void loadModels();
  }, [loadModels]);

  useEffect(() => {
    void refresh();
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void refresh();
    }, 2000);
    return () => window.clearInterval(timer);
  }, [refresh]);

  useEffect(() => {
    return subscribeFleetMachineRemoved((id) => {
      if (chatAgent === id) {
        setChatAgent(null);
        setChatTrace(null);
        setChatError("");
        setChatPrompt("");
        setFleetActiveConversation(null);
      }
      if (agentId === id) {
        setAgentTouched(false);
        setAgentId("local");
      }
      if (trace?.agentId === id) {
        setOpenId(null);
        setTrace(null);
      }
      void refresh();
    });
  }, [agentId, chatAgent, refresh, trace?.agentId]);

  useEffect(() => {
    const next = preferredAgent(status?.machines ?? [], agentId, agentTouched);
    if (next) setAgentId(next);
  }, [status, agentId, agentTouched]);

  useEffect(() => {
    if (!openId || !api.isTauri()) return;
    let stop = false;
    const load = async () => {
      try {
        const next = await api.fleetTaskTrace(openId);
        if (!stop) setTrace(next);
      } catch {
        if (!stop) setTrace(null);
      }
    };
    void load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void load();
    }, 2000);
    return () => {
      stop = true;
      window.clearInterval(timer);
    };
  }, [openId]);

  const loadChatModels = useCallback(
    async (agent: string) => {
      if (!api.isTauri()) return;
      setChatModelsBusy(true);
      try {
        const worker = await api.fleetWorkerModels(agent);
        if (!alive.current) return;
        if (worker.models.length > 0) {
          setChatModels(worker.models);
          setChatModelsFromWorker(true);
          setChatModelId((prev) => {
            const known = prev !== "" && worker.models.some((model) => model.id === prev);
            if (chatModelTouched.current && (prev === "" || known)) return prev;
            if (
              worker.currentModelId &&
              worker.models.some((model) => model.id === worker.currentModelId)
            ) {
              return worker.currentModelId;
            }
            return "";
          });
          return;
        }
        setChatModelsFromWorker(false);
        const local = models.length > 0 ? { models, currentModelId: modelId } : await api.fleetModels();
        if (!alive.current) return;
        setChatModels(local.models);
        setChatModelId((prev) => {
          const known = prev !== "" && local.models.some((model) => model.id === prev);
          if (chatModelTouched.current && (prev === "" || known)) return prev;
          if (
            local.currentModelId &&
            local.models.some((model) => model.id === local.currentModelId)
          ) {
            return local.currentModelId;
          }
          return "";
        });
      } catch {
        if (alive.current) setChatModelsFromWorker(false);
      } finally {
        if (alive.current) setChatModelsBusy(false);
      }
    },
    [modelId, models],
  );

  useEffect(() => {
    const id = chatTrace?.id;
    if (!id || !api.isTauri()) return;
    let stop = false;
    const load = async () => {
      try {
        const next = await api.fleetConversationTrace(id);
        if (!stop) setChatTrace(next);
      } catch {
        /* keep the last transcript */
      }
    };
    void load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void load();
    }, 2000);
    return () => {
      stop = true;
      window.clearInterval(timer);
    };
  }, [chatTrace?.id]);

  useEffect(() => {
    setFleetActiveConversation(chatTrace?.id || null);
  }, [chatTrace?.id]);

  useEffect(() => {
    let stop = false;
    const apply = () => {
      const request = takeFleetNav();
      if (!request || stop) return;
      setChatError("");
      setChatPrompt("");
      setOpenId(null);
      setTrace(null);
      if (request.kind === "new") {
        setChatAgent(request.agentId);
        setChatTrace(blankTrace(request.agentId));
        setChatDraftCwd("");
        chatModelTouched.current = false;
        void loadChatModels(request.agentId);
        return;
      }
      void (async () => {
        try {
          const next = await api.fleetConversationTrace(request.id);
          if (stop) return;
          setChatAgent(next.agentId);
          setChatTrace(next);
          setChatModelId(next.model || "");
          chatModelTouched.current = next.model !== "";
          void loadChatModels(next.agentId);
        } catch {
          if (!stop) setChatError(tr("fleet.conversationFailed"));
        }
      })();
    };
    apply();
    const unsubscribe = subscribeFleetNav(() => {
      if (!stop) apply();
    });
    return () => {
      stop = true;
      unsubscribe();
    };
  }, [loadChatModels, tr]);

  const openChatCwd = async () => {
    if (!chatAgent || !api.isTauri()) return;
    setChatError("");
    setChatBusy(true);
    try {
      const opened = await api.fleetConversationCreate(chatAgent, chatDraftCwd.trim());
      if (!alive.current) return;
      setChatTrace(await api.fleetConversationTrace(opened.id));
      if (opened.model) setChatModelId(opened.model);
    } catch (err) {
      if (!alive.current) return;
      const code = invokeError(err);
      setChatError(
        code.includes("cwd_not_absolute")
          ? tr("fleet.cwdRelative")
          : code.includes("machine_offline")
            ? tr("fleet.offlineHistory")
            : tr("fleet.conversationFailed"),
      );
    } finally {
      if (alive.current) setChatBusy(false);
    }
  };

  const sendChat = async () => {
    const id = chatTrace?.id;
    if (!id || !api.isTauri()) return;
    setChatError("");
    setChatBusy(true);
    try {
      await api.fleetConversationSend(id, chatPrompt, chatModelId);
      if (!alive.current) return;
      setChatPrompt("");
      setChatTrace(await api.fleetConversationTrace(id));
    } catch (err) {
      if (!alive.current) return;
      const code = invokeError(err);
      setChatError(
        code.includes("invalid_model")
          ? tr("fleet.modelInvalid")
          : code.includes("cwd_not_absolute")
            ? tr("fleet.cwdRelative")
            : code.includes("machine_offline")
              ? tr("fleet.offlineHistory")
              : tr("fleet.conversationFailed"),
      );
    } finally {
      if (alive.current) setChatBusy(false);
    }
  };

  const dispatch = async () => {
    setFormError("");
    if (!api.isTauri()) return;
    setBusy(true);
    try {
      await api.fleetDispatch(agentId.trim(), cwd.trim(), prompt, modelId);
      setPrompt("");
      await refresh();
    } catch (err) {
      const code = invokeError(err);
      setFormError(
        code.includes("cwd_not_absolute")
          ? tr("fleet.cwdRelative")
          : code.includes("invalid_model")
            ? tr("fleet.modelInvalid")
            : tr("fleet.dispatchFailed"),
      );
    } finally {
      setBusy(false);
    }
  };

  const cancel = async (id: string) => {
    if (!api.isTauri()) return;
    try {
      await api.fleetCancel(id);
      await refresh();
    } catch {
      setFormError(tr("fleet.dispatchFailed"));
    }
  };

  const chatAddress =
    status?.machines.find((machine) => machine.agentId === chatAgent)?.address ?? "";

  if (chatAgent) {
    return (
      <div className="fleet-page fleet-page--chat">
        <FleetConversation
          tr={tr}
          locale={locale}
          trace={chatTrace}
          address={chatAddress}
          readOnly={Boolean(chatTrace?.id) && chatTrace?.online === false}
          draftCwd={chatDraftCwd}
          models={chatModels}
          modelId={chatModelId}
          modelsBusy={chatModelsBusy}
          modelsFromWorker={chatModelsFromWorker}
          busy={chatBusy}
          error={chatError}
          onDraftCwd={setChatDraftCwd}
          onOpenCwd={() => void openChatCwd()}
          onModelId={(id) => {
            chatModelTouched.current = true;
            setChatModelId(id);
          }}
          onRefreshModels={() => void loadChatModels(chatAgent)}
          prompt={chatPrompt}
          onPrompt={setChatPrompt}
          onSend={() => void sendChat()}
          onClose={() => {
            setChatAgent(null);
            setChatTrace(null);
            setChatError("");
            setChatPrompt("");
          }}
        />
      </div>
    );
  }

  return (
    <FleetBoard
      tr={tr}
      status={status}
      tasks={tasks}
      trace={trace}
      agentId={agentId}
      cwd={cwd}
      prompt={prompt}
      models={models}
      modelId={modelId}
      modelsBusy={modelsBusy}
      modelsError={modelsError}
      busy={busy}
      formError={formError}
      onAgentId={(id) => {
        setAgentTouched(true);
        setAgentId(id);
      }}
      onCwd={setCwd}
      onPrompt={setPrompt}
      onModelId={(id) => {
        modelTouched.current = true;
        setModelId(id);
      }}
      onRefreshModels={() => void loadModels()}
      onDispatch={() => void dispatch()}
      onCancel={(id) => void cancel(id)}
      onOpen={setOpenId}
      onCloseTrace={() => {
        setOpenId(null);
        setTrace(null);
      }}
    />
  );
}

function blankTrace(agentId: string): FleetConversationTrace {
  return {
    id: "",
    agentId,
    cwd: "",
    model: "",
    remoteSessionId: "",
    sessionStale: false,
    title: "",
    status: "idle",
    online: false,
    waiting: false,
    entries: [],
    liveSteps: [],
  };
}

function invokeError(err: unknown) {
  return typeof err === "string" ? err : err instanceof Error ? err.message : "";
}
