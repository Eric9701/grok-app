import { sshListHosts } from "@/lib/api/ssh";
import { projectsList } from "@/lib/api/project";

export type RemoteProfile = {
  name: string;
  host: string;
  user: string;
  port: number;
  /** Omitted in existing JumpServer profiles. */
  kind?: "ssh" | "jump";
  keyPath?: string;
  sshAlias?: string;
  legacyHostKey?: boolean;
  group?: string;
  favorite?: boolean;
  lastUsed?: number;
};

const storageKey = "atlas.jumpServer.profiles.v1";
export function blankRemote(): RemoteProfile {
  return { kind: "ssh", name: "", host: "", user: "", port: 22 };
}

export function connectionProfile(p: RemoteProfile): RemoteProfile {
  const alias = p.sshAlias?.trim();
  return {
    name: p.name.trim() || alias || p.host.trim(),
    host: alias || p.host.trim(),
    user: alias ? "" : p.user.trim(),
    port: alias ? 0 : p.port,
    ...(p.kind === "ssh" ? { kind: "ssh" as const } : {}),
    ...(alias ? { sshAlias: alias } : p.keyPath !== undefined ? { keyPath: p.keyPath.trim() } : {}),
    ...(p.legacyHostKey === true ? { legacyHostKey: true } : {}),
    ...(p.group?.trim() ? { group: p.group.trim() } : {}),
    ...(p.favorite === true ? { favorite: true } : {}),
    ...(p.lastUsed && Number.isFinite(p.lastUsed) ? { lastUsed: p.lastUsed } : {}),
  };
}

export function validProfile(p: RemoteProfile) {
  if (!p.name || p.name.length > 64 || /[\x00-\x1f\x7f\u202a-\u202e\u2066-\u2069]/.test(p.name)) return false;
  if (p.sshAlias) return /^[a-z0-9_][a-z0-9_.-]{0,254}$/i.test(p.sshAlias);
  return /^[a-z0-9:][a-z0-9.:-]{0,252}$/i.test(p.host) &&
    /^[a-z0-9_.@][a-z0-9_.@-]{0,127}$/i.test(p.user) &&
    p.port > 0 && p.port <= 65535 && Number.isInteger(p.port) &&
    (p.keyPath === undefined || /^(?:[a-z]:[\\/]|\/)/i.test(p.keyPath));
}

export function address(p: RemoteProfile) {
  if (p.sshAlias) return "SSH Config · " + p.sshAlias;
  const host = p.host.includes(":") ? "[" + p.host + "]" : p.host;
  return p.user + "@" + host + ":" + p.port;
}

export function profiles(): RemoteProfile[] {
  try {
    const rows = JSON.parse(localStorage.getItem(storageKey) || "[]");
    if (!Array.isArray(rows)) return [];
    const result: RemoteProfile[] = [];
    for (const row of rows) {
      try {
        if (!Number.isInteger(row?.port)) continue;
        const p = connectionProfile(row);
        if (validProfile(p)) result.push(p);
      } catch { /* skip malformed rows individually */ }
    }
    return result;
  } catch { return []; }
}

export function saveProfiles(rows: RemoteProfile[]) {
  localStorage.setItem(storageKey, JSON.stringify(rows.map(connectionProfile)));
}

// Record actual PTY launches, not a click that failed before spawning.
export function rememberRemote(p: RemoteProfile) {
  try {
    const list = profiles();
    const saved = list.find(row => row.name === p.name && address(row) === address(p));
    if (!saved) return;
    saved.lastUsed = Date.now();
    saveProfiles(list);
  } catch { /* history is optional */ }
}

export function visibleProfiles(rows: RemoteProfile[], filter: "all" | "favorites" | "recent", group: string) {
  return rows.filter(p => (!group || p.group === group) &&
    (filter === "all" || (filter === "favorites" ? p.favorite : p.lastUsed)))
    .sort((a, b) => filter === "recent" ? (b.lastUsed ?? 0) - (a.lastUsed ?? 0)
      : Number(!!b.favorite) - Number(!!a.favorite) || (a.group ?? "").localeCompare(b.group ?? ""));
}

export type AliasChoice = { alias: string; detail: string; name: string; project?: boolean };

export async function loadAliases(): Promise<AliasChoice[]> {
  // Read only app-owned project metadata and the existing config parser.
  // Do not probe hosts or copy a resolved private key into the profile.
  const [config, projects] = await Promise.allSettled([sshListHosts(), projectsList()]);
  if (config.status === "rejected" && projects.status === "rejected") throw Error("UNAVAILABLE");
  const entries: AliasChoice[] = [];
  if (config.status === "fulfilled") {
    for (const h of config.value.hosts) {
      entries.push({ alias: h.alias, name: h.alias,
        detail: (h.user ? h.user + "@" : "") + (h.hostname || h.alias) + (h.port ? ":" + h.port : "") });
    }
  }
  if (projects.status === "fulfilled") {
    for (const p of projects.value) {
      if (p.trusted && p.sshAlias) entries.push({ alias: p.sshAlias, name: p.name || p.sshAlias, detail: p.sshAlias, project: true });
    }
  }
  return entries;
}
