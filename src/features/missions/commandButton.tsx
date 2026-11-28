import { useEffect } from "react";
import type { ComponentProps } from "react";
import { Button } from "../../design/primitives/controls";
import { registerCommand, runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";

export function useMissionCommand(
  id: string,
  title: string,
  run: () => void | Promise<void>,
  disabled = false,
) {
  useEffect(
    () =>
      registerCommand({
        id,
        title,
        category: "Missions",
        hidden: true,
        when: () => !disabled,
        run,
      }),
    [id, title, run, disabled],
  );
  return () => {
    void Promise.resolve(runCommand(id)).catch(showError);
  };
}

export function MissionButton({
  command,
  label,
  action,
  disabled,
  ...props
}: ComponentProps<typeof Button> & {
  command: string;
  label: string;
  action: () => void | Promise<void>;
}) {
  const run = useMissionCommand(command, label, action, disabled);
  return (
    <Button {...props} disabled={disabled} onClick={run}>
      {props.children ?? label}
    </Button>
  );
}
