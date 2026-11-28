export function displayAgentPath(root: string, path: string): string {
  const windows = /^[a-z]:[\\/]|^\\\\/i.test(root);
  const normalized = windows ? path.replaceAll("\\", "/") : path;
  const prefix =
    (windows ? root.replaceAll("\\", "/") : root).replace(/\/$/, "") + "/";
  if (
    windows
      ? normalized.toLowerCase() === prefix.slice(0, -1).toLowerCase()
      : normalized === prefix.slice(0, -1)
  )
    return ".";
  const inside = windows
    ? normalized.toLowerCase().startsWith(prefix.toLowerCase())
    : normalized.startsWith(prefix);
  const relative = normalized.slice(prefix.length);
  return inside && !relative.split("/").includes("..") ? relative || "." : path;
}
