export type Link =
  | { kind: "fragment"; fragment: string }
  | { kind: "file"; path: string }
  | { kind: "external"; url: string }
  | { kind: "blocked"; scheme: string };

export function classifyLink(
  target: string,
  root: string,
  source: string,
): Link {
  const value = target.trim();
  if (value.startsWith("#")) {
    try {
      return { kind: "fragment", fragment: decodeURIComponent(value.slice(1)) };
    } catch {
      return { kind: "blocked", scheme: "invalid fragment" };
    }
  }
  const scheme = /^([a-z][a-z\d+.-]*):/i.exec(value)?.[1].toLowerCase();
  if (scheme || value.startsWith("//")) {
    const actual = scheme ?? "https";
    const url = URL.parse(scheme ? value : `https:${value}`);
    return (actual === "http" || actual === "https") && url
      ? { kind: "external", url: url.href }
      : { kind: "blocked", scheme: actual };
  }
  const separator = root.startsWith("/") ? "/" : "\\";
  const prefix = root.endsWith(separator) ? root : root + separator;
  if (!source.startsWith(prefix))
    return { kind: "blocked", scheme: "outside workspace" };
  let path: string;
  try {
    path = decodeURIComponent(value.split(/[?#]/, 1)[0]);
  } catch {
    return { kind: "blocked", scheme: "invalid path" };
  }
  if (
    !path ||
    path.includes("\\") ||
    path.includes(":") ||
    [...path].some((character) => character.charCodeAt(0) < 32)
  )
    return { kind: "blocked", scheme: "invalid path" };
  const segments = path.startsWith("/")
    ? []
    : source.slice(prefix.length).split(separator).slice(0, -1);
  for (const part of path.split("/")) {
    if (!part || part === ".") continue;
    if (part === "..") {
      if (!segments.length)
        return { kind: "blocked", scheme: "outside workspace" };
      segments.pop();
    } else segments.push(part);
  }
  return { kind: "file", path: prefix + segments.join(separator) };
}
