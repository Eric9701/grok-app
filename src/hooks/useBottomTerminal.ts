/**
 * Project shells are restored from slices. JumpServer PTYs stay mounted per chat.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  addBottomTerminalTab,
  forgetTerminalChat,
  bottomTerminalProjectKey,
  closeAllBottomTerminalTabs,
  closeBottomTerminal,
  closeBottomTerminalTab,
  droppedBottomTerminalTabIds,
  emptyBottomTerminalState,
  loadBottomTerminalHeight,
  saveBottomTerminalHeight,
  setActiveBottomTerminalTab,
  setBottomTerminalHeight,
  switchTerminalContext,
  toggleBottomTerminal,
  type JumpProfile,
  type BottomTerminalTab,
  type TerminalWorkspace,
  type BottomTerminalState,
} from "@/lib/bottomTerminal";
import { isDesktopHost, listen } from "@/lib/api/host";
import { killTerminalPtySessions } from "@/lib/terminalPtySession";

export function useBottomTerminal(
  projectId: string | null | undefined, chatId?: string | null,
): {
  parkedTabs: BottomTerminalTab[];
  state: BottomTerminalState;
  toggle: () => void;
  addTab: (jump?: JumpProfile, owner?: string) => void;
  closeTab: (id: string) => void;
  closeAllTabs: () => void;
  activateTab: (id: string) => void;
  setHeight: (height: number, maxPx?: number) => void;
  closePanel: () => void;
} {
  const project = bottomTerminalProjectKey(projectId);
  const chat = chatId || null;
  const [workspace, setWorkspace] = useState<TerminalWorkspace>(() => ({
    project, chat, projects: new Map(), parked: new Map(),
    visible: {
      ...emptyBottomTerminalState(),
      height: loadBottomTerminalHeight(typeof localStorage !== "undefined" ? localStorage : null),
    },
  }));
  // Update before committing the new chat. An effect would briefly associate
  // the old terminal with the new chat (and could unmount the PTY).
  const current = switchTerminalContext(workspace, project, chat);
  if (current !== workspace) setWorkspace(current);
  const state = current.visible;
  const setState = useCallback((update: (s: BottomTerminalState) => BottomTerminalState) => {
    setWorkspace(prev => ({ ...prev, visible: update(prev.visible) }));
  }, []);

  useEffect(() => {
    if (!isDesktopHost()) return;
    const off = listen<string>("jump-terminal://closed", id => {
      setWorkspace(prev => forgetTerminalChat(prev, id));
    });
    return () => { void off.then(unlisten => unlisten()).catch(() => undefined); };
  }, []);

  const toggle = useCallback(() => {
    setState((s) => toggleBottomTerminal(s));
  }, []);

  const addTab = useCallback((jump?: JumpProfile, owner?: string) => {
    setWorkspace(prev => {
      const chat = owner || prev.chat;
      if (jump && !chat) return prev;
      // A freshly created chat ID may arrive before the next React render.
      const current = jump && chat && !prev.chat
        ? switchTerminalContext(prev, prev.project, chat) : prev;
      if (jump && current.chat !== chat) return prev;
      const visible = addBottomTerminalTab(current.visible,
        jump && chat ? { jump, name: jump.name, chatId: chat } : undefined);
      return { ...current, visible };
    });
  }, []);

  const parkedTabs = useMemo(() => Array.from(current.parked.values()).flatMap(slice => slice.tabs), [current.parked]);
  const mounted = useRef<BottomTerminalState>(state);
  useEffect(() => {
    const next = { ...state, tabs: [...state.tabs, ...parkedTabs] };
    const dropped = droppedBottomTerminalTabIds(mounted.current, next);
    mounted.current = next;
    if (dropped.length) void killTerminalPtySessions(dropped);
  }, [state, parkedTabs]);

  const closeTab = useCallback((id: string) => {
    setState((s) => closeBottomTerminalTab(s, id));
  }, []);

  const closeAllTabs = useCallback(() => {
    setState((s) => closeAllBottomTerminalTabs(s));
  }, []);

  const activateTab = useCallback((id: string) => {
    setState((s) => setActiveBottomTerminalTab(s, id));
  }, []);

  const setHeight = useCallback((height: number, maxPx?: number) => {
    setState((s) => {
      const next = setBottomTerminalHeight(s, height, maxPx);
      if (next.height !== s.height) {
        saveBottomTerminalHeight(
          next.height,
          typeof localStorage !== "undefined" ? localStorage : null,
        );
      }
      return next;
    });
  }, []);

  const closePanel = useCallback(() => {
    setState((s) => closeBottomTerminal(s));
  }, []);

  return {
    parkedTabs,
    state,
    toggle,
    addTab,
    closeTab,
    closeAllTabs,
    activateTab,
    setHeight,
    closePanel,
  };
}
