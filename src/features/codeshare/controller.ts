// Codeshare state for one host connection. As owner it follows `share.*` events of the
// local host; as guest (the host's hello has `codeshare-guest`) it follows the guest's
// scope, the participants, and chat.
import type { HostConnection } from "../../host/connection";
import type { HelloResult } from "../../protocol/generated/HelloResult";
import type { SharePermissions } from "../../protocol/generated/SharePermissions";
import type { ShareStart } from "../../protocol/generated/ShareStart";
import type { ShareParticipants } from "../../protocol/generated/ShareParticipants";
import { showError } from "../../shell/toasts";
import type { ShareProposal } from "../../protocol/generated/ShareProposal";
import { codeshareStore } from "./store";

export interface GuestSession {
  guestId: string;
  hostName: string;
  root: string;
  permissions: SharePermissions;
  name: string;
}

const CHAT_KEEP = 200;

export class CodeshareController {
  private stops: (() => void)[] = [];
  readonly guest: boolean;

  constructor(
    readonly host: HostConnection,
    hello: HelloResult,
    session?: GuestSession,
  ) {
    this.guest = hello.capabilities.includes("codeshare-guest");
    codeshareStore.setState({
      controller: this,
      role: null,
      share: null,
      participants: [],
      me: null,
      hostName: null,
      root: null,
      chat: [],
      audit: [],
      joinRequests: [],
      invite: null,
      proposals: [],
      fundedAccounts: [],
      lost: false,
      sharedSessions: [],
      sharedTerminals: [],
    });
    if (this.guest) this.startGuest(session);
    else if (hello.capabilities.includes("share")) this.startOwner();
  }

  private participants(list: ShareParticipants) {
    const me = codeshareStore.getState().me;
    const mine = list.participants.find((item) => item.id === me?.id);
    codeshareStore.setState({
      participants: list.participants,
      ...(me && mine
        ? {
            me: {
              ...me,
              colour: mine.colour,
              permissions: this.guest
                ? (mine.permissions ?? me.permissions)
                : null,
            },
          }
        : {}),
    });
  }

  private proposal(proposal: ShareProposal) {
    codeshareStore.setState(({ proposals }) => ({
      proposals: [
        ...proposals.filter((item) => item.id !== proposal.id),
        proposal,
      ].slice(-500),
    }));
  }

  private loadProposals() {
    void this.host
      .call("agents.listProposals", {})
      .then(({ proposals }) => codeshareStore.setState({ proposals }))
      .catch(showError);
  }

  private startOwner() {
    const { host } = this;
    this.stops.push(
      host.on("share.proposal", (proposal) => this.proposal(proposal)),
      host.on("share.state", ({ share }) => {
        const previous = codeshareStore.getState().share;
        codeshareStore.setState({
          share,
          role: share ? "owner" : null,
          me: share
            ? {
                id: "owner",
                name: share.displayName,
                colour: 1,
                permissions: null,
              }
            : null,
          root: share?.root ?? null,
          joinRequests:
            share?.joinRequests.filter((item) => item.status === "pending") ??
            [],
          ...(share && previous?.shareId === share.shareId
            ? {}
            : {
                participants: [],
                chat: [],
                audit: [],
                invite: null,
                proposals: [],
              }),
        });
      }),
      host.on("share.participantsChanged", (list) => this.participants(list)),
      host.on("share.joinRequested", (request) =>
        codeshareStore.setState(({ joinRequests }) => ({
          joinRequests: [
            ...joinRequests.filter(
              (item) => item.requestId !== request.requestId,
            ),
            ...(request.status === "pending" ? [request] : []),
          ],
        })),
      ),
      host.on("share.audit", ({ entry }) =>
        codeshareStore.setState(({ audit }) => ({
          audit: [...audit, entry].slice(-500),
        })),
      ),
      host.on("share.chat", (message) =>
        codeshareStore.setState(({ chat }) => ({
          chat: [...chat, message].slice(-CHAT_KEEP),
        })),
      ),
    );
    void host
      .call("share.status", {})
      .then(async ({ share }) => {
        if (!share) return;
        codeshareStore.setState({
          share,
          role: "owner",
          root: share.root,
          me: {
            id: "owner",
            name: share.displayName,
            colour: 1,
            permissions: null,
          },
          joinRequests: share.joinRequests.filter(
            (item) => item.status === "pending",
          ),
        });
        this.participants(await host.call("share.participants", {}));
        this.loadProposals();
        const audit = await host.call("share.audit", {
          shareId: share.shareId,
        });
        codeshareStore.setState({ audit: audit.entries.slice(-500) });
      })
      .catch(showError);
  }

  private startGuest(session?: GuestSession) {
    const { host } = this;
    codeshareStore.setState({
      role: "guest",
      hostName: session?.hostName ?? null,
      root: session?.root ?? null,
      me: session
        ? {
            id: session.guestId,
            name: session.name,
            colour: 2,
            permissions: session.permissions,
          }
        : null,
    });
    this.stops.push(
      host.on("share.participantsChanged", (list) => this.participants(list)),
      host.on("share.proposal", (proposal) => this.proposal(proposal)),
      host.on("share.guestScope", (scope) => {
        const me = codeshareStore.getState().me;
        codeshareStore.setState({
          sharedSessions: scope.sharedSessions,
          sharedTerminals: scope.sharedTerminals,
          fundedAccounts: scope.fundedAccounts,
          ...(me ? { me: { ...me, permissions: scope.permissions } } : {}),
        });
      }),
      host.on("share.chat", (message) =>
        codeshareStore.setState(({ chat }) => ({
          chat: [...chat, message].slice(-CHAT_KEEP),
        })),
      ),
      host.on("share.ended", () => codeshareStore.setState({ lost: true })),
    );
    void host
      .call("share.participants", {})
      .then((list) => this.participants(list))
      .catch(showError);
    this.loadProposals();
  }

  // Owner actions.
  start(params: ShareStart) {
    return this.host.call("share.start", params);
  }
  stop() {
    return this.host.call("share.stop", {});
  }
  async createInvite(expiresInMinutes?: number) {
    const invite = await this.host.call("share.createInvite", {
      expiresInMinutes,
    });
    codeshareStore.setState({ invite });
    return invite;
  }
  accept(requestId: string) {
    return this.host.call("share.acceptJoin", { requestId });
  }
  reject(requestId: string) {
    return this.host.call("share.rejectJoin", { requestId });
  }
  setPermissions(guestId: string, permissions: SharePermissions) {
    return this.host.call("share.setPermissions", { guestId, permissions });
  }
  kick(guestId: string) {
    return this.host.call("share.kick", { guestId });
  }
  markSession(sessionId: string, shared: boolean) {
    return this.host.call("share.markSessionShared", { sessionId, shared });
  }
  markTerminal(ptyId: string, shared: boolean) {
    return this.host.call("share.markTerminalShared", { ptyId, shared });
  }

  // Everyone.
  sendChat(text: string) {
    return this.host.call("share.chatSend", { text });
  }
  openFile(path: string | null) {
    return this.host.call("share.openFile", path ? { path } : {});
  }

  dispose() {
    this.stops.forEach((stop) => stop());
    if (codeshareStore.getState().controller === this)
      codeshareStore.setState({
        controller: null,
        role: null,
        me: null,
        share: null,
      });
  }
}
