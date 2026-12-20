/** API domain: settings */

import {
  invoke,
  isTauri,
} from "./host";

export type BrowserSitePolicy = {
  scope: "local" | "trusted" | "all";
  sites: { pattern: string; access: "read" | "interact" }[];
};

export type ComposerPrefsScope = "global" | "project" | "session";

/** One Atlas Relay agent. Address and token belong to this row only. */
export interface AtlasRelayAgentRecord {
  url?: string | null;
  token?: string | null;
  id?: string | null;
  /** Catalog id for this connection. Empty follows the CLI default. */
  modelId?: string | null;
  enabled?: boolean;
}

export interface WikiLibraryRecord {
  id: string;
  name: string;
  path: string;
  agentDefault?: boolean;
}

export interface TokenControls {
  suppressTurnSummary: boolean;
  suppressTitleRefresh: boolean;
  autoCompactPercent: number | null;
  mcpOutputBytes: number | null;
}

export interface EffectiveTokenControls {
  version: 1;
  maxTurns: number | null;
  turnSummary: boolean;
  titleRefresh: boolean;
}

export function activeTokenControls() {
  return invoke<EffectiveTokenControls | null>("active_token_controls");
}

export interface AppSettings {
  tokenControls?: TokenControls;
  wallpaperXSearchMode?: string;
  theme: string;
  locale: string;
  sessionDataMode: string;
  manualCliPath: string | null;
  /**
   * Enterprise Atlas CLI install/update base (`…/atlas/cli`).
   * Empty = env `ATLAS_CLI_MIRROR` or the Host built-in default.
   */
  atlasCliMirror?: string | null;
  /**
   * CLI launch backend: `native` (default) or `wsl` (Windows only — spawn via wsl.exe).
   */
  cliBackend?: string;
  /** Optional WSL distro when cliBackend is wsl. Empty = default distro. */
  wslDistro?: string | null;
  /** Path to atlas inside WSL (e.g. atlas, ~/.atlas/bin/atlas). */
  wslCliPath?: string | null;
  /**
   * Linux-native GROK_HOME when cliBackend is wsl.
   * Empty = distro ~/.grok. Must not be /mnt/… .
   */
  wslGrokHome?: string | null;
  permissionPolicy: string;
  modelId: string | null;
  effort: string | null;
  mode: string;
  onboardingDone: boolean;
  setupSkipped: boolean;
  /** First-run wizard finished (CLI gate + optional auth). */
  setupWizardCompleted?: boolean;
  /** User skipped account/provider step during setup. */
  authSetupDeferred?: boolean;
  defaultOpenTarget?: string;
  /** global | project | session — where model/permission chips are remembered */
  composerPrefsScope?: ComposerPrefsScope | string;
  /** API mode: `host:port` of a remote ACP server. When set, sessions connect
   *  over TCP instead of spawning the local CLI. Empty/unset = local spawn. */
  acpServerAddr?: string | null;
  /** Atlas Relay agent endpoint. With `atlasRelayAgentEnabled`, the app dials
   *  this relay and bridges ACP to a local Atlas CLI. */
  atlasRelayAgentUrl?: string | null;
  /** `agent_id` query on the relay agent socket. */
  atlasRelayAgentId?: string | null;
  /** `token` query on the relay agent socket. Empty omits it. */
  atlasRelayAgentToken?: string | null;
  /** Up to 4 relay agents. Each has its own URL, token, and agent id. */
  atlasRelayAgents?: AtlasRelayAgentRecord[];
  /** Keep the relay agent connected, including after the next launch. */
  atlasRelayAgentEnabled?: boolean;
  /** Seconds between WebSocket Pings to Atlas Relay. 0 uses the 15s default. */
  atlasRelayAgentHealthSecs?: number;
  /** Sidebar Atlas Cloud webview. Empty until set in Settings → Atlas. */
  atlasCloudSiteUrl?: string | null;
  /** Fleet leader accepts remote `atlas agent --grok-ws-url` workers. */
  fleetListenEnabled?: boolean;
  /** `host:port` for the fleet WebSocket. */
  fleetBind?: string | null;
  /** Shared `/ws` secret. Status shows only the last four characters. */
  fleetToken?: string | null;
  /** OpenSSH Host aliases with watch enabled. */
  sshWatchAliases?: string[] | null;
  /** Personal knowledge-base directories. One may be the agent default. */
  wikiLibraries?: WikiLibraryRecord[] | null;
  /** Turns for one knowledge-base compile step. 1–20; other values become 6. */
  wikiCompileMaxTurns?: number | null;
  /** Minutes one knowledge-base compile step may run. 1–60; other values become 15. */
  wikiCompileTimeoutMin?: number | null;
  /** Model id for knowledge-base compile. Empty uses the app model. */
  wikiCompileModelId?: string | null;
  /** Timed import into the agent-default knowledge base. */
  wikiSessionSchedule?: {
    enabled?: boolean;
    frequency?: string;
    time?: string;
    weekdays?: number[];
    lastRunAt?: string | null;
    nextRunAt?: string | null;
    lastStatus?: string;
    lastError?: string;
  } | null;
  /** Max warm/live agent processes (default 3). */
  maxConcurrentAgents?: number;
  /** Recycle idle agent processes after N minutes (default 30). */
  agentIdleMinutes?: number;
  /** Pure stream silence before cancel prompt, seconds (default 120). */
  streamStallSeconds?: number;
  /**
   * When true, headless paths that use `--output-format streaming-messages-json`
   * also pass `--include-partial-messages` (CLI 0.2.117+) for incremental
   * `stream_event` deltas. Default false. Soft-fails on older CLIs.
   * Only valid with streaming-messages-json (Remote IM upgrades format when on).
   */
  includePartialMessages?: boolean;
  /**
   * When true, App API keys go in the OS keychain.
   * Default false: keys stay in secrets.json (0600). Official login uses auth.json.
   */
  storeApiKeysInKeychain?: boolean;
  /**
   * OS-level sandbox for spawned agents: off | workspace | read-only | strict | devbox.
   * Default "off". Passed as `grok --sandbox <profile>` / GROK_SANDBOX on spawn.
   */
  sandboxProfile?: string;
  /** Show multi-root workspace UI (#1194). Default true. */
  multiRootWorkspaceEnabled?: boolean;
  /** Last workspace id hint for new chats. */
  recentWorkspaceId?: string | null;

  maxAgentTurns?: number | null;
  /**
   * Headless background-wait after first turn: `wait` | `no_wait` | `timeout`.
   * CLI 0.2.117+ (`--no-wait-for-background` / `--background-wait-timeout`).
   * Default `wait` (omit flags). Soft-fails on older CLIs.
   */
  backgroundWaitPolicy?: string;
  /**
   * Seconds for `--background-wait-timeout` when policy is `timeout` (1–3600).
   * Default 600.
   */
  backgroundWaitTimeoutSec?: number;
  preferredAgent?: string;
  /**
   * Optional path for `grok agent --agent-profile <PATH>`.
   * Empty = omit flag (CLI default). Soft-respawns on change.
   */
  agentProfilePath?: string;
  /**
   * Optional inline subagent definitions JSON for top-level `grok --agents <JSON>`.
   * Empty = omit flag. Must be a JSON object map when set; invalid values reject save.
   * Soft-respawns on change. Does not write into shared ~/.grok.
   */
  agentsJson?: string;
  experimentalMemory?: boolean;
  /**
   * Enable CLI TodoGate (turn-end nudge when todos still pending / in_progress).
   * Default false. Spawns with top-level `--todo-gate` (CLI 0.2.117+). Soft-respawns.
   */
  todoGateEnabled?: boolean;
  /**
   * Max TodoGate fires per prompt (1–20, default 3). Config-only key
   * `todo_gate_max_fires_per_prompt` (no CLI flag). Independent agent-home
   * writes apply; shared mode stores the App setting only (never rewrites
   * `~/.grok`). Soft-respawns on change.
   */
  todoGateMaxFiresPerPrompt?: number;
  /**
   * Compaction mode for spawned agents (CLI 0.2.117+):
   * summary | transcript | segments. Maps to `--compaction-mode` /
   * GROK_COMPACTION_MODE. Default "summary". Soft-respawns on change.
   */
  compactionMode?: string;
  /**
   * Segments detail (CLI 0.2.117+): none | minimal | balanced | verbose.
   * Only affects segments mode (`--compaction-detail` / GROK_COMPACTION_DETAIL).
   * Default "verbose". Soft-respawns on change.
   */
  compactionDetail?: string;
  /**
   * Prefire two-pass compaction (CLI 0.2.117+).
   * Default false. Writes agent-home `two_pass_compaction_enabled` in
   * independent mode; spawn sets `GROK_TWO_PASS_COMPACTION`. Soft-respawns.
   */
  twoPassCompactionEnabled?: boolean;
  disableWebSearch?: boolean;
  /**
   * Inject MCP official-aux (isolated grok -p + official auth): web_search,
   * all x_* tools, vision_describe. Default true. Requires CLI login or
   * official API key; UI disables when unavailable. Soft-respawns.
   */
  /** Inject official-aux MCP on **custom** main route only (never official Grok). */
  officialAuxInject?: boolean;
  /** With inject on: also load user extension MCPs (default false — keeps official-aux fast). */
  officialAuxWithUserMcp?: boolean;
  /**
   * Let a local Atlas chat read and operate one approved page.
   * Default false. Grants are not stored in settings.
   */
  browserAutomationEnabled?: boolean;
  browserAutomationPolicy?: BrowserSitePolicy;
  /**
   * When true, spawn with top-level `--no-ask-user` (CLI ≥ 0.2.117) so the
   * agent does not emit ask-user questionnaires. Default false. Soft-respawns.
   * Per-session override: `SessionMeta.noAskUser`.
   */
  noAskUser?: boolean;
  /**
   * Built-in tool ids denied via CLI `--disallowed-tools a,b`.
   * Default empty. Coexists with `disableWebSearch`; changes soft-respawn.
   */
  disallowedTools?: string[];
  /**
   * Built-in tool ids allowlisted via CLI `--tools a,b`.
   * Default empty = omit flag (CLI default all tools). When non-empty,
   * restricts the agent to listed tools. Coexists with `disallowedTools`
   * (allowlist restricts; denylist still applies). Changes soft-respawn.
   */
  allowedTools?: string[];
  planEnabled?: boolean;
  /**
   * When true, ask Grok to lane large work into a background workflow or
   * background subagents. Default false. The next composer message is wrapped,
   * and the next agent spawn sends the same paragraph as ACP `_meta.rules`.
   */
  directorEnabled?: boolean;
  subagentsEnabled?: boolean;
  /**
   * Enable CLI subagent worktree snapshot (CLI 0.2.117+).
   * Default false. Writes agent-home `subagent_worktree_snapshot_enabled` in
   * independent mode; spawn sets `GROK_SUBAGENT_WORKTREE_SNAPSHOT`. Soft-respawns.
   */
  subagentWorktreeSnapshotEnabled?: boolean;
  /**
   * Enable CLI auto-wake (`[features].auto_wake`). Default false (opt-in).
   * When on, Grok Build may inject a synthetic turn after background work
   * completes (CLI-side). Independent mode writes agent-home keys. Shared
   * mode injects a `GROK_CONFIG` overlay (does not rewrite `~/.grok`).
   * Soft-respawns on change.
   */
  autoWakeEnabled?: boolean;
  /**
   * Enable Grok Build workflows (`workflows_enabled` in agent-home config).
   * Default false. Independent mode writes the top-level key; soft-respawns.
   * No in-app runner — scripts run via CLI / Rhai `workflow` tool.
   */
  workflowsEnabled?: boolean;
  useLeader?: boolean;
  /** Reopen last active chat once after launch (default false → draft new chat). */
  reopenLastSession?: boolean;
  /** Last successfully opened session id (startup restore). */
  lastSessionId?: string | null;
  /** Project of lastSessionId when it belonged to one (hint only). */
  lastProjectId?: string | null;
  /** Sidebar project folder ids the user collapsed (missing ⇒ expanded). */
  sidebarCollapsedProjectIds?: string[];
  /** One-shot crowded-tree auto-collapse (#1230). After true, empty = expand all. */
  sidebarCollapseDefaultMigrated?: boolean;
  /**
   * Sidebar Default workspace section expanded. Default true (open).
   * Missing / undefined ⇒ open (legacy installs before this pref).
   */
  sidebarOtherSessionsOpen?: boolean;
  /**
   * Named sidebar Spaces (Work / Personal / …). Empty ⇒ default space only.
   * UI grouping — not a git workspace.
   */
  projectSpaces?: Array<{ id: string; name: string }>;
  /** Active Space view: `"all"` or a space id. Missing ⇒ All projects. */
  activeProjectSpaceId?: string | null;
  /** projectId → spaceId. Missing / default space ⇒ unassigned. */
  projectSpaceById?: Record<string, string>;
  voiceId?: string;
  voiceDictationAutoSend?: boolean;
  voiceKeepAgentsOnEnd?: boolean;
  /** Composer dictation STT engine: `official` (xAI) or `custom` (OpenAI-compatible). */
  sttEngine?: string;
  /** Base URL for the custom STT endpoint, e.g. https://api.groq.com/openai/v1. */
  sttCustomBaseUrl?: string | null;
  /** Optional upstream model id for the custom STT endpoint. */
  sttCustomModel?: string | null;
  /** Optional language hint for the custom STT endpoint. */
  sttCustomLanguage?: string | null;
  /**
   * Chinese output script for dictation on Whisper-family custom endpoints:
   * `auto` (follow app UI locale) | `simplified` | `traditional`.
   * Sent as the OpenAI-compatible `prompt` field.
   */
  sttZhScript?: string;
  /** Window close hides to tray when true (default). */
  closeToTray?: boolean;
  /**
   * When true (default), closing the window still hides to tray if any
   * scheduled task is enabled — so host automation_runner keeps ticking.
   * Not a daemon; full quit still pauses schedules.
   */
  keepTrayForSchedules?: boolean;
  /**
   * macOS: optional LaunchAgent helper that starts the full app at login /
   * after crash. Default false. Not a headless scheduler.
   */
  schedulesLaunchAgent?: boolean;
  /** Start the app when the user logs into the OS (default false). */
  launchAtLogin?: boolean;
  /**
   * While a local task is running, ask the OS not to idle-sleep.
   * The screen may still turn off. Default true.
   */
  preventSleepWhileRunning?: boolean;
  /** Desktop notification when an agent turn finishes (default true). */
  notifyOnTurnDone?: boolean;
  /** Desktop notification when the agent requests permission (default true). */
  notifyOnPermission?: boolean;
  /** Outbound route: system | manual | none. */
  proxyMode?: string;
  /** Proxy URL used by Manual mode. */
  proxyUrl?: string | null;
  /** Comma-separated hosts bypassing the proxy. */
  proxyNoProxy?: string | null;
  /**
   * Allow CLI install when the mirror has no published SHA-256 (default false).
   * Mismatch always fails. Prefer fixing the mirror over enabling this.
   */
  allowUnverifiedCliInstall?: boolean;
  /** Last App-managed CLI install checksum result (`true` = verified). */
  lastCliChecksumVerified?: boolean | null;
  /**
   * Tool audit ledger retention days: `7` | `30` | `90` | `0` (unlimited).
   * Applied on write/rotate and explicit prune. Default 0.
   */
  auditLedgerRetentionDays?: number;
  /** `shared` uses the system Tabularis directory. `isolated` uses app data. */
  tabularisDataDirMode?: string | null;
  /** Inject `tabularis --mcp` into new agent sessions. Default on. */
  tabularisMcpEnabled?: boolean;
  /** Optional absolute path to the headless Tabularis binary. */
  tabularisBinaryPath?: string | null;
  /**
   * Composer 输入框使用的编辑器：`legacy`（内置，默认）| `tiptap`（Markdown 编辑器，实验性）。
   * 缺省即 `legacy`，读取处按缺省处理，不做一次性迁移。
   */
  composerEditor?: string;
}

export interface ReasoningEffort {
  id: string;
  value: string;
  label: string;
  description?: string;
  isDefault?: boolean;
}

export interface AvailableModel {
  id: string;
  label: string;
  source: string;
  isDefault?: boolean;
  /** Per-model efforts from CLI models_cache; omit/empty → static fallback. */
  reasoningEfforts?: ReasoningEffort[];
  /** Model context window in tokens (live-merged from `initialize` first). */
  contextWindow?: number | null;
  /** Selectable windows from CLI `info.context_windows` (catalog order). */
  contextWindows?: number[] | null;
  /** Plaintext, non-managed section in shared `~/.atlas/config.toml`. */
  editable?: boolean;
}

export interface AvailableModelsResult {
  models: AvailableModel[];
  defaultModelId: string;
  origin?: string | null;
  fetchedAt?: string | null;
}

export interface ComposerPrefs {
  modelId: string;
  effort: string;
  mode: string;
  permissionPolicy: string;
  scope: string;
  source: string;
  /** `official` or a custom provider id. Missing on older chats. */
  providerId?: string | null;
  /**
   * Soft-fail detail when live `session/set_model` did not apply.
   * Only present on mutating commands such as `composer_prefs_set`.
   */
  applyWarning?: string | null;
}

export async function settingsGet() {
  return invoke<AppSettings>("settings_get");
}

/** Path of a store JSON file quarantined after corrupt parse (one-shot). */
export async function storeTakeQuarantine() {
  return invoke<string | null>("store_take_quarantine");
}

export async function modelsListAvailable() {
  return invoke<AvailableModelsResult>("models_list_available");
}

/** Append one `[model.<id>]` section to shared `~/.atlas/config.toml`. */
export async function providersAtlasModelAdd(body: {
  id: string;
  model: string;
  name: string;
  description?: string;
  baseUrl: string;
  apiBackend: string;
  contextWindow: number;
  apiKey: string;
  supportsVision?: boolean;
}) {
  return invoke<void>("providers_atlas_model_add", { body });
}

export interface AtlasModelEditView {
  id: string;
  model: string;
  name: string;
  description: string;
  baseUrl: string;
  apiBackend: string;
  contextWindow: number;
  hasApiKey: boolean;
  supportsVision: boolean;
}

export async function providersAtlasModelGet(id: string) {
  return invoke<AtlasModelEditView>("providers_atlas_model_get", { id });
}

/** Read the stored plaintext API key of one non-managed section on explicit reveal. */
export async function providersAtlasModelRevealKey(id: string) {
  return invoke<string>("providers_atlas_model_reveal_key", { id });
}

export async function providersAtlasModelUpdate(body: {
  id: string;
  model: string;
  name: string;
  description?: string;
  baseUrl: string;
  apiBackend: string;
  contextWindow: number;
  apiKey?: string;
  supportsVision?: boolean;
}) {
  return invoke<void>("providers_atlas_model_update", { body });
}

export async function providersAtlasModelDelete(id: string) {
  return invoke<void>("providers_atlas_model_delete", { id });
}

/** Write shared `[models].default` and return the catalog the settings list reads. */
export async function providersAtlasModelSetDefault(id: string) {
  return invoke<AvailableModelsResult>("providers_atlas_model_set_default", { id });
}

/** Run `atlas models refresh`, then return the catalog the composer reads. */
export async function modelsRefreshCatalog() {
  return invoke<AvailableModelsResult>("models_refresh_catalog");
}

export async function composerPrefsResolve(opts?: {
  projectId?: string | null;
  sessionId?: string | null;
}) {
  return invoke<ComposerPrefs>("composer_prefs_resolve", {
    projectId: opts?.projectId ?? null,
    sessionId: opts?.sessionId ?? null,
  });
}

export async function composerPrefsSet(body: {
  projectId?: string | null;
  sessionId?: string | null;
  modelId?: string | null;
  effort?: string | null;
  mode?: string | null;
  permissionPolicy?: string | null;
  /** `official` or a custom section id. Omitted leaves the stored provider. */
  providerId?: string | null;
}) {
  return invoke<ComposerPrefs>("composer_prefs_set", {
    projectId: body.projectId ?? null,
    sessionId: body.sessionId ?? null,
    modelId: body.modelId ?? null,
    effort: body.effort ?? null,
    mode: body.mode ?? null,
    permissionPolicy: body.permissionPolicy ?? null,
    providerId: body.providerId ?? null,
  });
}

export async function settingsSet(settings: Record<string, unknown>) {
  return invoke<AppSettings>("settings_set", { settings });
}

/** Update live Host permission policy + persist at configured prefs scope. */
export async function sessionSetPolicy(
  policy: string,
  opts?: { projectId?: string | null; sessionId?: string | null },
) {
  if (!isTauri()) return null;
  return invoke<ComposerPrefs>("session_set_policy", {
    policy,
    projectId: opts?.projectId ?? null,
    sessionId: opts?.sessionId ?? null,
  });
}

/** Switch live agent model + persist at configured prefs scope. */
export async function sessionSetModel(
  modelId: string,
  opts?: { projectId?: string | null; sessionId?: string | null },
) {
  if (!isTauri()) return null;
  return invoke<ComposerPrefs>("session_set_model", {
    modelId,
    projectId: opts?.projectId ?? null,
    sessionId: opts?.sessionId ?? null,
  });
}

/**
 * Set the live session's context window (`session/set_model` `_meta.contextWindow`).
 * Does not change the stored model or reasoning effort. Official routes only.
 */
export async function sessionSetContextWindow(
  tokens: number,
  opts?: { sessionId?: string | null },
) {
  if (!isTauri()) return;
  return invoke<void>("session_set_context_window", {
    tokens,
    sessionId: opts?.sessionId ?? null,
  });
}

/** Live `x.ai/session/info` payload for `/context`. */
export async function sessionContextInfo(sessionId?: string | null) {
  if (!isTauri()) return null;
  return invoke<unknown>("session_context_info", {
    sessionId: sessionId ?? null,
  });
}

export async function secretsGetMasked() {
  return invoke<{
    hasOfficialKey: boolean;
    hasRelayKey: boolean;
    hasPexelsKey: boolean;
    hasSttCustomKey: boolean;
    /** Per-provider-preset custom STT key presence (ADR-0001). */
    sttCustomKeys?: Record<string, boolean>;
    relayBaseUrl: string | null;
    defaultModel: string | null;
  }>("secrets_get_masked");
}

export async function secretsSet(body: {
  officialApiKey?: string;
  relayBaseUrl?: string;
  relayApiKey?: string;
  pexelsApiKey?: string;
  defaultModel?: string;
  sttCustomApiKey?: string;
  /** Provider preset id the custom STT key belongs to (ADR-0001). */
  sttCustomApiKeyProvider?: string;
}) {
  return invoke("secrets_set", {
    officialApiKey: body.officialApiKey ?? null,
    relayBaseUrl: body.relayBaseUrl ?? null,
    relayApiKey: body.relayApiKey ?? null,
    pexelsApiKey: body.pexelsApiKey ?? null,
    defaultModel: body.defaultModel ?? null,
    sttCustomApiKey: body.sttCustomApiKey ?? null,
    sttCustomApiKeyProvider: body.sttCustomApiKeyProvider ?? null,
  });
}

export async function providerPing() {
  return invoke<{ ok: boolean; class: string; message: string }>("provider_ping");
}

export async function importGrokCli() {
  return invoke("import_grok_cli_config");
}

export async function importGrokGo() {
  return invoke("import_grok_go_config");
}

