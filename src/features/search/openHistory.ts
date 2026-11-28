const history = new Map<string, string[]>();
export function rememberFile(workspace: string, file: string) {
  const files = history.get(workspace) ?? [];
  history.set(
    workspace,
    [file, ...files.filter((path) => path !== file)].slice(0, 20),
  );
}
export function recentFiles(workspace: string) {
  return history.get(workspace) ?? [];
}
