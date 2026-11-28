export type AttentionCondition = "plan" | "permission" | "merge";

export class MissionAttention {
  private notices = new Map<
    string,
    Map<string, { condition: AttentionCondition; dismiss(): void }>
  >();

  update(
    mission: string,
    task: string,
    condition: AttentionCondition | undefined,
    show: () => () => void,
  ) {
    const notices = this.notices.get(mission);
    const previous = notices?.get(task);
    if (previous?.condition === condition) return;

    previous?.dismiss();
    if (condition) {
      const next = notices ?? new Map();
      next.set(task, { condition, dismiss: show() });
      this.notices.set(mission, next);
    } else if (notices) {
      notices.delete(task);
      if (notices.size === 0) this.notices.delete(mission);
    }
  }

  clearMission(mission: string) {
    for (const notice of this.notices.get(mission)?.values() ?? []) {
      notice.dismiss();
    }
    this.notices.delete(mission);
  }

  clear() {
    for (const mission of this.notices.keys()) this.clearMission(mission);
  }
}
