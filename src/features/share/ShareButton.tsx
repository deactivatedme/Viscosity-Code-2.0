import { useEffect, useId } from "react";
import { Button } from "../../design/primitives/controls";
import { showError, showToast } from "../../shell/toasts";
import { registerCommand, runCommand } from "../../shell/commands";
import { encodeShare } from "./codec";
import type { ShareItem } from "./model";

export async function copyShare(item: ShareItem) {
  const code = await encodeShare(item);
  await navigator.clipboard.writeText(code);
  showToast(
    `Share code copied · ${code.length.toLocaleString("en-US")} characters`,
  );
  return code.length;
}

export function ShareButton({
  item,
  label = "Copy Share Code",
  disabled = false,
}: {
  item: () => ShareItem;
  label?: string;
  disabled?: boolean;
}) {
  const id = "share.copy." + useId();
  useEffect(
    () =>
      registerCommand({
        id,
        title: label,
        category: "Share",
        hidden: true,
        when: () => !disabled,
        run: async () => {
          try {
            await copyShare(item());
          } catch (error) {
            showError(error);
          }
        },
      }),
    [id, label, item, disabled],
  );
  return (
    <Button size="sm" disabled={disabled} onClick={() => void runCommand(id)}>
      {label}
    </Button>
  );
}
