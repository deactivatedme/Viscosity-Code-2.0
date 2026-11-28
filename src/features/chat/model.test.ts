import { expect, test } from "vitest";
import {
  chatGroup,
  greetingId,
  workbenchState,
  workbenchPixels,
} from "./model";

test.each([
  [0, "evening"],
  [4, "evening"],
  [5, "morning"],
  [9, "morning"],
  [11, "morning"],
  [12, "afternoon"],
  [17, "afternoon"],
  [18, "evening"],
  [21, "evening"],
])("greeting at %s", (hour, part) => {
  expect(greetingId(Number(hour))).toBe(`chat.greeting.${part}`);
});
test("groups past chats at local midnight and across month and year boundaries", () => {
  const now = new Date(2026, 0, 1, 0, 1);
  const value = (day: number) => new Date(2025, 11, day, 23, 59).toISOString();
  expect(chatGroup(now.toISOString(), now)).toBe("Today");
  expect(chatGroup(value(31), now)).toBe("Yesterday");
  expect(chatGroup(value(25), now)).toBe("Previous 7 Days");
  expect(chatGroup(value(24), now)).toBe("Older");
});
test("workbench opens for content, remembers dismissal and maximizes narrow layouts", () => {
  expect(workbenchState("", null, true, 800)).toEqual({
    visible: false,
    maximized: false,
  });
  const tabs = "tabs",
    terminal = "terminal";
  expect(workbenchState(tabs, null, false, 1280)).toEqual({
    visible: true,
    maximized: false,
  });
  expect(workbenchState(tabs, tabs, false, 1280).visible).toBe(false);
  expect(workbenchState(terminal, tabs, false, 1050)).toEqual({
    visible: true,
    maximized: true,
  });
  expect(workbenchState(tabs, null, true, 1600).maximized).toBe(true);
  expect(workbenchState(tabs, null, false, 1050, true).maximized).toBe(false);
  expect(workbenchPixels(2, 1280)).toBe(360);
  expect(workbenchPixels(90, 1280)).toBe(960);
});
