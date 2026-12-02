// @vitest-environment jsdom
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { HostConnection } from "../../host/connection";
import { PanelTestResults } from "./PanelTestResults";

const toasts = vi.hoisted(() => ({ errors: [] as unknown[] }));
vi.mock("../../shell/toasts", () => ({
  showError: (error: unknown) => toasts.errors.push(error),
}));
afterEach(cleanup);

test("a failed read is reported once and the next change reads again", async () => {
  const handlers = new Map<string, () => void>();
  const calls: unknown[] = [];
  let fail = true;
  const host = {
    call: (_method: string, params: unknown) => {
      calls.push(params);
      return fail
        ? Promise.reject(new Error("Disconnected"))
        : Promise.resolve({ rows: [], hasMore: false });
    },
    on: (event: string, handler: () => void) => {
      handlers.set(event, handler);
      return () => handlers.delete(event);
    },
  } as unknown as HostConnection;
  vi.useFakeTimers();
  try {
    render(<PanelTestResults host={host} workspaceId="w" />);
    await act(() => vi.runAllTimersAsync());
    expect(toasts.errors).toHaveLength(1);
    fail = false;
    handlers.get("agents.overviewChanged")?.();
    await act(() => vi.runAllTimersAsync());
    expect(calls).toEqual([
      { limit: 200, workspaceId: "w" },
      { limit: 200, workspaceId: "w" },
    ]);
    expect(toasts.errors).toHaveLength(1);
    expect(
      screen.getByText("No validation results recorded for the agents shown."),
    ).toBeTruthy();
  } finally {
    vi.useRealTimers();
  }
});
