import { useEffect } from "react";
import { registerCommand, runCommand } from "./commands";
import { showError } from "./toasts";

export function useAction(
  id: string,
  title: string,
  category: string,
  run: () => void | Promise<void>,
  disabled = false,
) {
  useEffect(
    () =>
      registerCommand({
        id,
        title,
        category,
        hidden: true,
        run,
        when: () => !disabled,
      }),
    [id, title, category, run, disabled],
  );
  return () => void Promise.resolve(runCommand(id)).catch(showError);
}
