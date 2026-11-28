export type Separator = "/" | "\\";

export function parentPath(path: string, separator: Separator) {
  const index = path.lastIndexOf(separator);
  return index === 0 ? separator : path.slice(0, index);
}

export function joinPath(
  directory: string,
  name: string,
  separator: Separator,
) {
  return (
    (directory.endsWith(separator) ? directory : directory + separator) + name
  );
}

export function validateInlineName(name: string, rename = false) {
  if (!name.trim()) return "Enter a name.";
  if (name.includes("\\") || name.includes("\0"))
    return "Names cannot contain a backslash or NUL.";
  if (
    name
      .split("/")
      .some((segment) => !segment || segment === "." || segment === "..")
  )
    return "Use nonempty path segments other than . or ...";
  if (rename && name.includes("/"))
    return "Enter a name without a directory path.";
}

export function nameParts(name: string, directory = false) {
  const dot = directory ? -1 : name.lastIndexOf(".");
  return dot <= 0
    ? { stem: name, extension: "" }
    : { stem: name.slice(0, dot), extension: name.slice(dot) };
}

export function copyName(name: string, attempt: number, directory = false) {
  if (attempt === 0) return name;
  const { stem, extension } = nameParts(name, directory);
  return `${stem} copy${attempt === 1 ? "" : ` ${attempt}`}${extension}`;
}
