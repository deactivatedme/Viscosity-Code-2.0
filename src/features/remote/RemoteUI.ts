import { create } from "zustand";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import type { ServerProfile } from "../../protocol/generated/ServerProfile";
import type { ServerOptions } from "../../protocol/generated/ServerOptions";
import type { ServerState } from "../../protocol/generated/ServerState";
import type { ServerFacts } from "../../protocol/generated/ServerFacts";
import type { ServerLatency } from "../../protocol/generated/ServerLatency";
import type { SshDiagnostic } from "../../protocol/generated/SshDiagnostic";
import type { ServerConnect } from "../../protocol/generated/ServerConnect";
import type { ServerAttached } from "../../protocol/generated/ServerAttached";
import type { TunnelStatus } from "../../protocol/generated/TunnelStatus";
import { confirm } from "../../design/primitives/Dialog";
import { pick } from "../../design/primitives/QuickPick";
import { showError, showToast } from "../../shell/toasts";
import { RemoteTerminals } from "./remoteTerminals";

type Prompt = { label: string; submit(value?: string): void };
export const remoteStore = create<{
  profiles: ServerProfile[];
  states: Record<string, ServerState>;
  facts: Record<string, ServerFacts>;
  /** The latest measured round trips per server. */
  latency: Record<string, ServerLatency>;
  diagnostics: Record<string, SshDiagnostic>;
  tunnels: TunnelStatus[];
  prompt?: Prompt;
}>(() => ({
  profiles: [],
  states: {},
  facts: {},
  latency: {},
  diagnostics: {},
  tunnels: [],
}));

/** Stands in for a server profile id where the view is about this window's own backend. */
export const LOCAL_HOST = "local-host";

export type RemoteTarget = {
  profile: ServerProfile;
  connectionId: string;
  directory: string;
};
export type RemoteNavigation = {
  local: RemoteUI;
  /** The remote workspace on screen. */
  attached?: RemoteTarget;
  /** A remote workspace kept attached while the local host is on screen. */
  background?: {
    target: RemoteTarget;
    /** `disconnected`: lost, and the host is not restoring the SSH connection. */
    state: "attached" | "reconnecting" | "disconnected";
  };
  reveal?: string;
  /** Closes the remote workspace, on screen or in the background. */
  returnLocal(reveal?: string): Promise<void>;
  openRemote(info: ServerAttached, target: RemoteTarget): Promise<void>;
  workLocally(): Promise<void>;
  resumeRemote(): Promise<void>;
};

export class RemoteUI {
  readonly terminals: RemoteTerminals;
  private stops: (() => void)[];

  constructor(readonly host: HostConnection) {
    this.terminals = new RemoteTerminals(host);
    this.stops = [
      host.on("servers.state", (state) =>
        remoteStore.setState(({ states }) => ({
          states: { ...states, [state.serverId]: state },
        })),
      ),
      host.on("tunnels.changed", (tunnel) =>
        remoteStore.setState(({ tunnels }) => ({
          tunnels: [
            ...tunnels.filter((item) => item.tunnelId !== tunnel.tunnelId),
            ...(tunnel.state === "removed" ? [] : [tunnel]),
          ],
        })),
      ),
      host.on("servers.latency", (latency) => this.measured(latency)),
      // Connection states have no cursor: after a loss the stored ones may be stale.
      host.on("host.eventsLost", () => void this.refresh().catch(showError)),
    ];
    void this.refresh().catch(showError);
  }

  dispose() {
    this.stops.forEach((stop) => stop());
    this.terminals.dispose();
  }

  async refresh() {
    const [profiles, states, tunnels] = await Promise.all([
      this.host.call("servers.list", {}),
      this.host.call("servers.connections", {}),
      this.host.call("tunnels.list", {}),
    ]);
    remoteStore.setState({
      profiles,
      states: Object.fromEntries(
        states.map((state) => [state.serverId, state]),
      ),
      tunnels,
    });
  }

  async save(options: ServerOptions, id?: string) {
    const profile = id
      ? await this.host.call("servers.update", { serverId: id, options })
      : await this.host.call("servers.create", options);
    await this.refresh();
    return profile;
  }

  choose() {
    return pick({
      placeholder: "Choose a remote server",
      items: remoteStore.getState().profiles.map((profile) => ({
        id: profile.id,
        label: profile.options.name,
        description: address(profile.options),
        value: profile,
      })),
    });
  }

  measured(latency: ServerLatency) {
    remoteStore.setState(({ latency: all }) => ({
      latency: { ...all, [latency.serverId]: latency },
    }));
  }

  /** Shows a failure's cause, detail and suggested fix in the server view, or clears it. */
  diagnose(serverId: string, value?: SshDiagnostic) {
    remoteStore.setState(({ diagnostics }) => {
      const next = { ...diagnostics };
      if (value) next[serverId] = value;
      else delete next[serverId];
      return { diagnostics: next };
    });
  }

  /**
   * Runs a remote action for a server. A failure that carries a diagnostic is shown in
   * full in the server view; the error is still thrown for the caller's own handling.
   */
  async guard<T>(serverId: string, work: () => Promise<T>) {
    this.diagnose(serverId);
    try {
      return await work();
    } catch (error) {
      const diagnostic = asDiagnostic(error);
      if (diagnostic) this.diagnose(serverId, diagnostic);
      throw error;
    }
  }

  async connect(profile: ServerProfile) {
    const request: ServerConnect = { serverId: profile.id };
    const update = (value?: SshDiagnostic) => this.diagnose(profile.id, value);
    update();
    const jump = remoteStore
      .getState()
      .profiles.find(({ id }) => id === profile.options.jumpServerId);
    if (jump?.options.authMethod === "password") {
      const password = await secret(`Password for ${jump.options.name}`);
      if (password === undefined) return;
      request.jumpPassword = password;
    }
    if (profile.options.authMethod === "password") {
      const password = await secret(`Password for ${profile.options.name}`);
      if (password === undefined) return;
      request.password = password;
    }
    for (let step = 0; step < 6; step++) {
      try {
        const { connectionId, facts } = await this.host.call(
          "servers.connect",
          request,
        );
        remoteStore.setState(({ facts: prior }) => ({
          facts: { ...prior, [profile.id]: facts },
        }));
        update();
        return connectionId;
      } catch (error) {
        const diagnostic = asDiagnostic(error);
        if (!diagnostic) throw error;
        const hop = diagnostic.hop === "jump" && jump ? jump : profile;
        const isJump = hop !== profile;
        if (
          diagnostic.kind === "host_key_unknown" &&
          diagnostic.fingerprintSha256
        ) {
          const choice = await confirm({
            title: "Unknown SSH host key",
            body: `The authenticity of ${hop.options.host} cannot be established. ${diagnostic.keyType ?? "SSH"} key fingerprint is ${diagnostic.fingerprintSha256}. Compare it with the server’s real fingerprint before continuing.`,
            cancelId: "cancel",
            actions: [
              { id: "once", label: "Connect Once" },
              {
                id: "remember",
                label: "Trust and Connect",
                variant: "primary",
              },
              { id: "cancel", label: "Cancel" },
            ],
          });
          if (choice === "cancel") return;
          request[isJump ? "acceptJumpHostKey" : "acceptHostKey"] = {
            fingerprintSha256: diagnostic.fingerprintSha256,
            remember: choice === "remember",
          };
          continue;
        }
        if (diagnostic.kind === "passphrase_required") {
          const passphrase = await secret(`Passphrase for ${hop.options.name}`);
          if (passphrase === undefined) return;
          request[isJump ? "jumpPassphrase" : "passphrase"] = passphrase;
          continue;
        }
        update(diagnostic);
        return;
      }
    }
    showToast("SSH authentication could not be completed.", { kind: "error" });
  }

  async disconnect(connectionId: string) {
    await this.host.call("servers.disconnect", { connectionId });
    await this.refresh();
  }

  /** Reads the server's facts and both round trips again. */
  async probe(profile: ServerProfile, connectionId: string) {
    const [facts, latency] = await Promise.all([
      this.host.call("servers.probe", { connectionId }),
      this.host.call("servers.latency", { connectionId }),
    ]);
    remoteStore.setState((state) => ({
      facts: { ...state.facts, [profile.id]: facts },
    }));
    this.measured(latency);
  }

  async forget(profile: ServerProfile, diagnostic: SshDiagnostic) {
    const { host, port } =
      (diagnostic.hop === "jump"
        ? remoteStore
            .getState()
            .profiles.find(({ id }) => id === profile.options.jumpServerId)
        : profile
      )?.options ?? profile.options;
    if (
      (await confirm({
        title: "Forget stored SSH host key?",
        body: `Remove the key for ${host}:${port} from Viscosity Code’s known_hosts. Compare the replacement fingerprint before trusting it.`,
        cancelId: "cancel",
        actions: [
          { id: "forget", label: "Forget Stored Key", variant: "primary" },
          { id: "cancel", label: "Cancel" },
        ],
      })) !== "forget"
    )
      return;
    await this.host.call("servers.forgetHostKey", {
      host,
      port,
      confirm: true,
    });
    remoteStore.setState(({ diagnostics }) => {
      const remaining = { ...diagnostics };
      delete remaining[profile.id];
      return { diagnostics: remaining };
    });
  }
}

function secret(label: string) {
  return new Promise<string | undefined>((resolve) => {
    remoteStore.setState({
      prompt: {
        label,
        submit: (value) => {
          remoteStore.setState({ prompt: undefined });
          resolve(value);
        },
      },
    });
  });
}

export function address(profile: ServerOptions) {
  return `${profile.username}@${profile.host}:${profile.port}`;
}

export function asDiagnostic(error: unknown): SshDiagnostic | undefined {
  const details = HostError.from(error).details;
  if (
    details &&
    typeof details === "object" &&
    "kind" in details &&
    "summary" in details &&
    "detail" in details
  ) {
    return details as SshDiagnostic;
  }
}
