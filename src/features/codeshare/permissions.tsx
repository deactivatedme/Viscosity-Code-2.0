import type { SharePermissions } from "../../protocol/generated/SharePermissions";
import { confirm } from "../../design/primitives/Dialog";

export const PERMISSIONS: {
  key: keyof SharePermissions;
  label: string;
  description: string;
}[] = [
  {
    key: "edit",
    label: "Edit",
    description: "Edit, create, rename, and delete files in this folder.",
  },
  {
    key: "propose",
    label: "Propose",
    description:
      "Suggest prompts for shared agent sessions; you send or dismiss each one.",
  },
  {
    key: "terminal",
    label: "Terminal",
    description:
      "Type into terminals you share. This runs commands on this computer.",
  },
  {
    key: "git",
    label: "Git",
    description: "Stage, unstage, and commit in this repository.",
  },
  {
    key: "meteredDirect",
    label: "Funded API",
    description:
      "Send prompts directly on API accounts you fund, within their budget.",
  },
];

const confirmedTerminal = new Set<string>();

/** The first time terminal input is granted, state plainly what it means. */
export async function terminalWarning(name: string) {
  if (confirmedTerminal.has("session")) return true;
  const action = await confirm({
    title: `Let ${name} type into shared terminals?`,
    body: (
      <>
        This lets {name} run commands on this computer, with your user
        account&apos;s access to files, credentials, and the network. Only allow
        it for someone you trust.
      </>
    ),
    actions: [
      { id: "allow", label: "Allow terminal input", variant: "primary" },
      { id: "cancel", label: "Cancel" },
    ],
    cancelId: "cancel",
  });
  if (action !== "allow") return false;
  confirmedTerminal.add("session");
  return true;
}
