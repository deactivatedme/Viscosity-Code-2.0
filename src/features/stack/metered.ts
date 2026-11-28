import { confirm } from "../../design/primitives/Dialog";
import { HostError } from "../../host/connection";

export function meteredRequest(error: unknown) {
  const result = HostError.from(error);
  const details = result.details;
  if (
    result.code !== "permission_denied" ||
    !details ||
    typeof details !== "object" ||
    !("meteredAccount" in details) ||
    typeof details.meteredAccount !== "string"
  )
    return;
  return { id: details.meteredAccount, message: result.message };
}

export async function confirmMetered(message: string) {
  return (
    (await confirm({
      title: "Use metered API?",
      body: message,
      actions: [
        { id: "allow", label: "Use metered API", variant: "primary" },
        { id: "cancel", label: "Cancel" },
      ],
      cancelId: "cancel",
    })) === "allow"
  );
}
