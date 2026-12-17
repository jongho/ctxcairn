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
