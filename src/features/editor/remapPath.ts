export function remapPath(oldPath: string, newPath: string, path: string) {
  if (path === oldPath) return newPath;
  const separator = oldPath.startsWith("/") ? "/" : "\\";
  const prefix = oldPath.endsWith(separator) ? oldPath : oldPath + separator;
  return path.startsWith(prefix)
    ? (newPath.endsWith(separator) ? newPath : newPath + separator) +
        path.slice(prefix.length)
    : path;
}
