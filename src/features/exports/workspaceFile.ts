import type { HostConnection } from "../../host/connection";
import { HostError } from "../../host/connection";
import { confirm } from "../../design/primitives/Dialog";
import { joinPath } from "../explorer/paths";

export async function writeArtifact(
  host: HostConnection,
  root: string,
  name: string,
  bytes: Uint8Array,
) {
  const path = joinPath(root, name, root.startsWith("/") ? "/" : "\\");
  let binary = "";
  for (let i = 0; i < bytes.length; i += 8192)
    binary += String.fromCharCode(...bytes.subarray(i, i + 8192));
  const dataBase64 = btoa(binary);
  try {
    await host.call("fs.writeBinary", { path, dataBase64, overwrite: false });
  } catch (error) {
    if (HostError.from(error).code !== "already_exists") throw error;
    if (
      (await confirm({
        title: `Overwrite ${name}?`,
        body: null,
        cancelId: "cancel",
        actions: [
          { id: "overwrite", label: "Overwrite", variant: "primary" },
          { id: "cancel", label: "Cancel" },
        ],
      })) !== "overwrite"
    )
      return;
    await host.call("fs.writeBinary", { path, dataBase64, overwrite: true });
  }
  return path;
}
