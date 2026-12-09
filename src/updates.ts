/**
 * Tells when a newer release is out. Nothing is downloaded or installed: the notice only links to the release page.
 *
 * GitHub's "latest release" is the newest published one (drafts and prereleases are left out), so a release is
 * announced once it is published. Checked about 10 seconds after start and then once a day, never in a dev build.
 */

const LATEST = "https://api.github.com/repos/jongho/ctxcairn/releases/latest";
export const RELEASES = "https://github.com/jongho/ctxcairn/releases";

export interface Release {
  /** `0.3.11`, without the leading `v`. */
  version: string;
  url: string;
}

/** `0.3.10` → [0, 3, 10]. Anything after a `-` or `+` (prerelease, build) is ignored. */
function parts(version: string): number[] {
  return version
    .replace(/^v/i, "")
    .split(/[-+]/)[0]
    .split(".")
    .map((p) => Number.parseInt(p, 10) || 0);
}

/** Whether `a` is a later version than `b`. */
export function newer(a: string, b: string): boolean {
  const x = parts(a);
  const y = parts(b);
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    const d = (x[i] ?? 0) - (y[i] ?? 0);
    if (d) return d > 0;
  }
  // Same numbers: a release is later than its own prerelease (`0.4.0` after `0.4.0-rc.1`).
  const pre = (v: string) => /^[^+]*-/.test(v.replace(/^v/i, ""));
  return pre(b) && !pre(a);
}

/** The latest published release, or undefined when it can't be read (offline, rate limited). */
export async function latestRelease(): Promise<Release | undefined> {
  try {
    // A stalled connection mustn't hold the check open: it is retried tomorrow anyway.
    const response = await fetch(LATEST, { headers: { Accept: "application/vnd.github+json" }, signal: AbortSignal.timeout(15_000) });
    if (!response.ok) return undefined;
    const body = (await response.json()) as { tag_name?: string; html_url?: string; draft?: boolean; prerelease?: boolean };
    if (!body.tag_name || body.draft || body.prerelease) return undefined;
    // Only this project's release pages are linked to.
    const url = body.html_url?.startsWith(`${RELEASES}/`) ? body.html_url : RELEASES;
    return { version: body.tag_name.replace(/^v/i, ""), url };
  } catch {
    return undefined;
  }
}
