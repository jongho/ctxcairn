// Remote addresses on the hosting services known by name: switching between HTTPS and SSH, and the web page.
// Other servers' address forms vary too much to guess, so nothing is offered for them.

const KNOWN = ["github.com", "gitlab.com", "bitbucket.org", "codeberg.org"];

interface Parts {
  host: string;
  /** `owner/repo`, without `.git`. */
  path: string;
  ssh: boolean;
}

/// Host and `owner/repo` of an address on a known host. User info (masked or not) is left out.
export function remoteParts(url: string): Parts | undefined {
  const https = /^https:\/\/(?:[^@/]+@)?([^/:]+)\/(.+?)(?:\.git)?\/?$/i.exec(url);
  const ssh = /^(?:ssh:\/\/)?git@([^/:]+)[:/](.+?)(?:\.git)?\/?$/i.exec(url);
  const m = https ?? ssh;
  if (!m) return undefined;
  const host = m[1].toLowerCase();
  if (!KNOWN.includes(host) || m[2].startsWith("/")) return undefined;
  return { host, path: m[2], ssh: !https };
}

/// The same repository over the other protocol: `git@host:owner/repo.git` ↔ `https://host/owner/repo.git`.
export function otherProtocol(url: string): { url: string; to: "ssh" | "https" } | undefined {
  const p = remoteParts(url);
  if (!p) return undefined;
  return p.ssh ? { url: `https://${p.host}/${p.path}.git`, to: "https" } : { url: `git@${p.host}:${p.path}.git`, to: "ssh" };
}

/// The repository's page on the web.
export function webPage(url: string): string | undefined {
  const p = remoteParts(url);
  return p && `https://${p.host}/${p.path}`;
}

export type HostKind = "github" | "gitlab" | "bitbucket" | "forgejo" | "git";

export function hostKind(host: string): HostKind {
  const h = host.split(":")[0].toLowerCase();
  if (h === "github.com") return "github";
  if (h === "gitlab.com" || h.startsWith("gitlab.")) return "gitlab";
  if (h === "bitbucket.org") return "bitbucket";
  if (h === "codeberg.org" || h.startsWith("gitea.") || h.startsWith("forgejo.")) return "forgejo";
  return "git";
}

/// What an address typed to browse is: how it is reached and where. `local` (a path or `file://`) is not browsed.
export function describeUrl(raw: string): { protocol: "https" | "http" | "ssh" | "git" | "local"; host: string; kind: HostKind } | undefined {
  const url = raw.trim();
  if (!url || url.startsWith("-") || /\s/.test(url) || /^[a-z][a-z0-9+.-]*::/i.test(url)) return undefined;
  if (/^file:\/\//i.test(url)) return { protocol: "local", host: "", kind: "git" };
  const scheme = /^([a-z][a-z0-9+.-]*):\/\/(?:[^@/]*@)?([^/]+)\/./i.exec(url);
  if (scheme) {
    const s = scheme[1].toLowerCase();
    const host = scheme[2].toLowerCase();
    const protocol = s === "file" ? "local" : s === "https" || s === "http" || s === "git" ? s : s === "ssh" || s === "git+ssh" ? "ssh" : undefined;
    return protocol && { protocol, host, kind: hostKind(host) };
  }
  // scp-like: [user@]host:path, but not a Windows drive (C:\…).
  const scp = /^(?:[^@/]+@)?([^/:\\]{2,}):(?!\/\/)(.+)$/.exec(url);
  if (scp) return { protocol: "ssh", host: scp[1].toLowerCase(), kind: hostKind(scp[1]) };
  if (/^([a-z]:[\\/]|[\\/~.])/i.test(url)) return { protocol: "local", host: "", kind: "git" };
  return undefined;
}

/// The address without user info, as kept in the recent list: a token must not stay in the settings.
export function withoutUser(url: string): string {
  return url.trim().replace(/^([a-z][a-z0-9+.-]*:\/\/)[^@/]*@/i, "$1");
}

/// The address as kept in the recent list: no user info, no trailing `/`, the scheme and host in lower case. The path
/// keeps its case and its `.git` as given, since some servers tell paths apart by case or don't take `.git`.
/// An `ssh://` address keeps its user name (`git@`): it says who to sign in as and holds no secret. Without it, opening
/// the address again would sign in as the local user. A password never stays.
export function cleanRemote(url: string): string {
  const trimmed = url.trim();
  const sshUser = /^(?:ssh|git\+ssh|ssh\+git):\/\/([^@/:]+)(?::[^@/]*)?@/i.exec(trimmed)?.[1];
  const plain = withoutUser(trimmed).replace(/\/+$/, "");
  const scheme = /^([a-z][a-z0-9+.-]*:\/\/)([^/]*)(.*)$/i.exec(plain);
  if (scheme) return `${scheme[1].toLowerCase()}${sshUser ? `${sshUser}@` : ""}${scheme[2].toLowerCase()}${scheme[3]}`;
  const scp = /^((?:[^@/]+@)?)([^/:\\]{2,})(:(?!\/\/).+)$/.exec(plain);
  return scp ? `${scp[1]}${scp[2].toLowerCase()}${scp[3]}` : plain;
}

/// What makes two addresses the same repository: as `cleanRemote`, without user info or a trailing `.git`. The app's
/// cache of browsed copies matches addresses the same way, so `…/repo` and `…/repo.git` are one entry and one copy.
export function remoteKey(url: string): string {
  return withoutUser(cleanRemote(url))
    .replace(/\.git$/i, "")
    .replace(/\/+$/, "");
}

/// The list with each repository once, the first of its addresses kept.
export function uniqueRemotes(list: string[]): string[] {
  const seen = new Set<string>();
  return list.filter((u) => {
    const k = remoteKey(u);
    if (seen.has(k)) return false;
    seen.add(k);
    return true;
  });
}

/// An address's short name: the repository, without `.git`.
export function remoteName(url: string): string {
  const last = url.replace(/[\\/]+$/, "").split(/[/:]/).pop() ?? url;
  return last.replace(/\.git$/i, "") || url;
}
