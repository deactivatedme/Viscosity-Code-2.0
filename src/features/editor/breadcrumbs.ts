import { joinPath } from "../explorer/paths";

export function breadcrumbSegments(root: string, path: string) {
  const separator = root.startsWith("/") ? "/" : "\\";
  const prefix = joinPath(root, "", separator);
  if (!path.startsWith(prefix)) return [];
  const parts = path.slice(prefix.length).split(separator).filter(Boolean);
  let directory = root;
  return parts.map((name, index) => {
    const entry = joinPath(directory, name, separator);
    const last = index === parts.length - 1;
    const segment = {
      name,
      path: entry,
      directory: last ? directory : entry,
      last,
    };
    directory = entry;
    return segment;
  });
}
