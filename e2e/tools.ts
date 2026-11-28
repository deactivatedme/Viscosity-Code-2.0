import { accessSync, constants } from "node:fs";
import { delimiter, join } from "node:path";

export function executableOnPath(name: string) {
  return (process.env.PATH ?? "")
    .split(delimiter)
    .filter(Boolean)
    .some((directory) => {
      try {
        accessSync(join(directory, name), constants.X_OK);
        return true;
      } catch {
        return false;
      }
    });
}

export function unavailableSshFixture() {
  if (process.platform !== "linux" || process.arch !== "x64")
    return "The private sshd fixture runs on Linux x86_64";
  try {
    accessSync("/usr/sbin/sshd", constants.X_OK);
  } catch {
    return "Remote tests require the optional openssh-server package";
  }
  if (!executableOnPath("ssh-keygen"))
    return "Remote tests require the optional openssh-client package";
}
