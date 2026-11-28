import { expect, it, vi } from "vitest";
import { MissionAttention } from "./attention";

it("dismisses plan and task toasts when their conditions resolve", () => {
  const attention = new MissionAttention();
  const dismissPlan = vi.fn();
  const dismissPermission = vi.fn();
  const dismissMerge = vi.fn();
  const showPlan = vi.fn(() => dismissPlan);
  const showPermission = vi.fn(() => dismissPermission);
  const showMerge = vi.fn(() => dismissMerge);

  attention.update("mission", "", "plan", showPlan);
  attention.update("mission", "", "plan", showPlan);
  expect(showPlan).toHaveBeenCalledTimes(1);
  attention.update("mission", "", undefined, showPlan);
  expect(dismissPlan).toHaveBeenCalledTimes(1);

  attention.update("mission", "task", "permission", showPermission);
  attention.update("mission", "task", "merge", showMerge);
  expect(dismissPermission).toHaveBeenCalledTimes(1);
  expect(showMerge).toHaveBeenCalledTimes(1);
  attention.update("mission", "task", undefined, showMerge);
  attention.update("mission", "task", undefined, showMerge);
  expect(dismissMerge).toHaveBeenCalledTimes(1);
});

it("clears a removed mission and clears all remaining notices on disposal", () => {
  const attention = new MissionAttention();
  const dismissFirst = vi.fn();
  const dismissSecond = vi.fn();
  attention.update("first", "task", "merge", () => dismissFirst);
  attention.update("second", "task", "permission", () => dismissSecond);
  attention.clearMission("first");
  expect(dismissFirst).toHaveBeenCalledOnce();
  expect(dismissSecond).not.toHaveBeenCalled();
  attention.clear();
  expect(dismissSecond).toHaveBeenCalledOnce();
});
