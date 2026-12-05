/** Display paths keep the useful ends; full paths remain available for copying. */
export function compactPluginPath(path: string): string {
  const normalized = path.replace(/\\/g, "/").replace(/^\/\/\?\//, "");
  const home = normalized.replace(
    /^(?:[A-Za-z]:\/Users\/[^/]+|\/Users\/[^/]+|\/home\/[^/]+)(?=\/)/i,
    "~",
  );
  if (home.length <= 56) return home;
  const parts = home.split("/");
  const tail = parts.pop() ?? "";
  return `${parts.slice(0, 3).join("/")}/…/${tail}`;
}

type ParsedSemver = {
  nums: [number, number, number];
  pre: string[];
};

function parseSemver(raw: string): ParsedSemver | null {
  const withoutBuild = raw.split("+")[0];
  const match = /^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$/.exec(withoutBuild);
  if (!match) return null;
  return {
    nums: [Number(match[1]), Number(match[2]), Number(match[3])],
    pre: match[4] ? match[4].split(".") : [],
  };
}

export function newerPluginVersion(current: string | null, next: string | null): boolean {
  if (!current || !next) return false;
  const a = parseSemver(current);
  const b = parseSemver(next);
  if (!a || !b) return false;
  for (let i = 0; i < 3; i++) {
    if (a.nums[i] !== b.nums[i]) return b.nums[i] > a.nums[i];
  }
  if (a.pre.length === 0 && b.pre.length === 0) return false;
  if (a.pre.length > 0 && b.pre.length === 0) return true;
  if (a.pre.length === 0 && b.pre.length > 0) return false;
  const len = Math.max(a.pre.length, b.pre.length);
  for (let i = 0; i < len; i++) {
    const segA = a.pre[i];
    const segB = b.pre[i];
    if (segA === undefined) return true;
    if (segB === undefined) return false;
    if (segA === segB) continue;
    const numA = /^\d+$/.test(segA) ? Number(segA) : null;
    const numB = /^\d+$/.test(segB) ? Number(segB) : null;
    if (numA !== null && numB !== null) return numB > numA;
    if (numA !== null) return false;
    if (numB !== null) return true;
    return segB > segA;
  }
  return false;
}

export function marketplaceSourceTarget(
  source: string,
): { kind: "url" | "path"; value: string } | null {
  if (/^https?:\/\//i.test(source)) return { kind: "url", value: source.replace(/\.git$/, "") };
  const ssh = /^git@([^:]+):(.+?)(?:\.git)?$/.exec(source);
  if (ssh) return { kind: "url", value: `https://${ssh[1]}/${ssh[2]}` };
  if (/^[\w.-]+\/[\w.-]+$/.test(source))
    return { kind: "url", value: `https://github.com/${source}` };
  if (/^(?:[A-Za-z]:[\\/]|\/|\\\\)/.test(source)) return { kind: "path", value: source };
  return null;
}

export function showMarketplaceSource(name: string, source: string): boolean {
  return (
    source !== name &&
    !(/^[\w.-]+\/[\w.-]+$/.test(source) && source.split("/")[1] === name)
  );
}
