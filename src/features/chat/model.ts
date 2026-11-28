export function greetingId(hour: number) {
  if (hour >= 5 && hour < 12) return "chat.greeting.morning";
  if (hour >= 12 && hour < 18) return "chat.greeting.afternoon";
  return "chat.greeting.evening";
}

export const chatGroups = [
  "Today",
  "Yesterday",
  "Previous 7 Days",
  "Older",
] as const;

export function chatGroup(
  timestamp: string,
  now = new Date(),
): (typeof chatGroups)[number] {
  const day = (time: Date) =>
    Date.UTC(time.getFullYear(), time.getMonth(), time.getDate());
  const distance = (day(now) - day(new Date(timestamp))) / 86_400_000;
  if (distance <= 0) return "Today";
  if (distance === 1) return "Yesterday";
  if (distance <= 7) return "Previous 7 Days";
  return "Older";
}

export function workbenchState(
  content: string,
  dismissed: string | null,
  maximized: boolean,
  width: number,
  narrowRestored = false,
) {
  const visible = !!content && content !== dismissed;
  return {
    visible,
    maximized: visible && (maximized || (width < 1100 && !narrowRestored)),
  };
}

export function workbenchPixels(percent: number, width: number) {
  return Math.min(
    Math.round(width * 0.75),
    Math.max(360, Math.round((width * percent) / 100)),
  );
}
