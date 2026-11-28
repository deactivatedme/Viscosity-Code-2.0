// @vitest-environment jsdom
import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import type { HostConnection } from "../../host/connection";
import type { Methods } from "../../protocol/methods";
import { Welcome } from "./Welcome";

test("shows an empty recent list returned by the host", async () => {
  const host: HostConnection = {
    kind: "ws",
    async call<M extends keyof Methods>(method: M) {
      if (method !== "workspace.recent")
        throw new Error(`Unexpected call to ${method}`);
      return { workspaces: [] } as Methods[M]["result"];
    },
    on: () => () => {},
    close: () => {},
  };
  render(<Welcome host={host} open={async () => {}} />);
  expect(await screen.findByText("No recent folders")).toBeTruthy();
});

test("shows the active voice's empty recent string after loading an empty list", async () => {
  const { settingsStore } = await import("../settings/settingsStore");
  const initial = settingsStore.getState();
  settingsStore.setState({ user: { "appearance.voice": "femboy" } });
  const host: HostConnection = {
    kind: "ws",
    async call<M extends keyof Methods>() {
      return { workspaces: [] } as Methods[M]["result"];
    },
    on: () => () => {},
    close: () => {},
  };
  const view = render(<Welcome host={host} open={async () => {}} />);
  try {
    expect(
      await screen.findByText("No recent folders yet… (｡•́︿•̀｡)"),
    ).toBeTruthy();
  } finally {
    view.unmount();
    settingsStore.setState(initial);
  }
});
