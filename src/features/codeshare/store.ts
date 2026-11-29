import { create } from "zustand";
import type { SharePermissions } from "../../protocol/generated/SharePermissions";
import type { ShareParticipant } from "../../protocol/generated/ShareParticipant";
import type { ShareState } from "../../protocol/generated/ShareState";
import type { ShareChat } from "../../protocol/generated/ShareChat";
import type { ShareJoinRequested } from "../../protocol/generated/ShareJoinRequested";
import type { ShareAuditEntry } from "../../protocol/generated/ShareAuditEntry";
import type { ShareInvite } from "../../protocol/generated/ShareInvite";
import type { ShareProposal } from "../../protocol/generated/ShareProposal";
import type { FundedAccountState } from "../../protocol/generated/FundedAccountState";
import type { CodeshareController } from "./controller";

export interface Me {
  id: string;
  name: string;
  colour: number;
  /** `null` for the owner, who can do everything. */
  permissions: SharePermissions | null;
}

export interface CodeshareState {
  controller: CodeshareController | null;
  role: "owner" | "guest" | null;
  share: ShareState | null;
  participants: ShareParticipant[];
  me: Me | null;
  hostName: string | null;
  root: string | null;
  sharedSessions: string[];
  sharedTerminals: string[];
  chat: ShareChat[];
  audit: ShareAuditEntry[];
  joinRequests: ShareJoinRequested[];
  invite: ShareInvite | null;
  proposals: ShareProposal[];
  /** Guest: funded API accounts and their budgets. */
  fundedAccounts: FundedAccountState[];
  /** Guest: the channel to the host dropped. */
  lost: boolean;
}

export const codeshareStore = create<CodeshareState>(() => ({
  controller: null,
  role: null,
  share: null,
  participants: [],
  me: null,
  hostName: null,
  root: null,
  sharedSessions: [],
  sharedTerminals: [],
  chat: [],
  audit: [],
  joinRequests: [],
  invite: null,
  proposals: [],
  fundedAccounts: [],
  lost: false,
}));

export const PERMISSION_LABELS: Record<keyof SharePermissions, string> = {
  edit: "edit",
  propose: "propose",
  terminal: "terminal",
  git: "git",
  meteredDirect: "metered_direct",
};

/** Whether this participant may use a permission (the owner always may). */
export function allowed(permission: keyof SharePermissions) {
  const { role, me } = codeshareStore.getState();
  if (role !== "guest") return true;
  return !!me?.permissions?.[permission];
}

export function useAllowed(permission: keyof SharePermissions) {
  return codeshareStore((state) =>
    state.role !== "guest" ? true : !!state.me?.permissions?.[permission],
  );
}

/** Tooltip for an action the guest lacks permission for. */
export function missingPermission(permission: keyof SharePermissions) {
  const host = codeshareStore.getState().hostName ?? "The host";
  return `Needs the ${PERMISSION_LABELS[permission]} permission. ${host} can grant it.`;
}

/** This window shows someone else's Codeshare session. */
export function isCodeshareGuest() {
  return codeshareStore.getState().controller?.guest === true;
}
