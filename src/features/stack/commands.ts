import { useEffect } from "react";
import { registerCommand, runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
export function useStackCommand(
  id: string,
  label: string,
  run: () => void | Promise<void>,
  disabled = false,
) {
  useEffect(
    () =>
      registerCommand({
        id,
        title: label,
        category: "Subscription Stack",
        hidden: true,
        when: () => !disabled,
        run,
      }),
    [id, label, run, disabled],
  );
  return () => void Promise.resolve(runCommand(id)).catch(showError);
}
