// @vitest-environment jsdom
import { cleanup, render } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { settingsStore } from "../settings/settingsStore";
import { Greeting } from "./ChatChrome";

afterEach(cleanup);

test.each(["default", "femboy"])(
  "the greeting renders its heading first and no mark (%s voice)",
  (voice) => {
    const previous = settingsStore.getState();
    settingsStore.setState({ user: { "appearance.voice": voice } });
    try {
      for (const welcome of [false, true]) {
        const { container, unmount } = render(<Greeting welcome={welcome} />);
        const block = container.firstElementChild!;
        expect(block.firstElementChild?.tagName).toBe("H1");
        expect(
          block.querySelectorAll("svg, img, [data-app-mark]"),
        ).toHaveLength(0);
        unmount();
      }
    } finally {
      settingsStore.setState(previous);
    }
  },
);
