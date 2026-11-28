export type NoticeKind =
  "finished" | "failed" | "permission" | "plan" | "merge" | "attention";
export type NoticeTarget = {
  kind: "session" | "mission";
  id: string;
  workspaceId: string;
};
export function shouldNotify(
  settings: {
    enabled: boolean;
    onTurnFinished: boolean;
    onNeedsAttention: boolean;
  },
  focused: boolean,
  kind: NoticeKind,
) {
  return (
    settings.enabled &&
    !focused &&
    (kind === "finished" || kind === "failed"
      ? settings.onTurnFinished
      : settings.onNeedsAttention)
  );
}
