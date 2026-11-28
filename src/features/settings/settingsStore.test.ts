import { afterEach, expect, test, vi } from "vitest";
import type { HostConnection } from "../../host/connection";
import type { Events, Methods } from "../../protocol/methods";
import {
  connectSettings,
  getSetting,
  loadWorkspaceSettings,
  setSetting,
} from "./settingsStore";

afterEach(() => vi.restoreAllMocks());

test("uses overrides, then user values, then defaults and follows setting events", async () => {
  let change: ((value: Events["settings.changed"]) => void) | undefined;
  const writes: unknown[] = [];
  const host: HostConnection = {
    kind: "ws",
    async call<M extends keyof Methods>(
      method: M,
      params: Methods[M]["params"],
    ) {
      if (method === "settings.getAll" && "scope" in params)
        return {
          values:
            params.scope === "user"
              ? { "editor.fontSize": 18, "editor.tabSize": 4 }
              : { "editor.fontSize": 24 },
        } as Methods[M]["result"];
      if (method === "settings.set") writes.push(params);
      return {} as Methods[M]["result"];
    },
    on<E extends keyof Events>(
      event: E,
      handler: (payload: Events[E]) => void,
    ) {
      if (event === "settings.changed") change = handler as typeof change;
      return () => {
        change = undefined;
      };
    },
    close() {},
  };
  await connectSettings(host);
  expect(getSetting("editor.fontSize")).toBe(18);
  expect(getSetting("editor.minimap")).toBe(false);
  await loadWorkspaceSettings("one");
  expect(getSetting("editor.fontSize")).toBe(24);
  expect(getSetting("editor.tabSize")).toBe(4);

  const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  change?.({ scope: "workspace:one", key: "editor.fontSize", value: 90 });
  expect(getSetting("editor.fontSize")).toBe(13);
  expect(warn).toHaveBeenCalledWith(expect.stringContaining("editor.fontSize"));
  change?.({ scope: "workspace:one", key: "editor.fontSize", value: null });
  expect(getSetting("editor.fontSize")).toBe(18);
  await setSetting("editor.fontSize", 21);
  await expect(setSetting("editor.fontSize", 50)).rejects.toThrow(
    /editor.fontSize/,
  );
  expect(writes).toEqual([
    { scope: "user", key: "editor.fontSize", value: 21 },
  ]);
});

test("rejects invalid enums and falls back to the registry default", async () => {
  const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  const host: HostConnection = {
    kind: "ws",
    async call<M extends keyof Methods>() {
      return { values: { "editor.wordWrap": "maybe" } } as Methods[M]["result"];
    },
    on: () => () => {},
    close() {},
  };
  await connectSettings(host);
  expect(getSetting("editor.wordWrap")).toBe("off");
  expect(warn).toHaveBeenCalledWith(expect.stringContaining("editor.wordWrap"));
});

test("search exclusion accepts only string arrays", async () => {
  const { validSetting } = await import("./registry");
  expect(validSetting("search.exclude", ["*.ts", "**/node_modules/**"])).toBe(
    true,
  );
  for (const value of ["*.ts", [true], { pattern: "*.ts" }])
    expect(validSetting("search.exclude", value)).toBe(false);
});
