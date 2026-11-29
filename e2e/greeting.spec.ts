import { expect, type Locator } from "@playwright/test";
import { wsConnection } from "../src/host/wsConnection";
import { resolveText, voiceChoices } from "../src/features/voice/strings";
import { workspaceTest } from "./workspace-fixture";

let connection: { endpoint: string; token: string } | undefined;
const test = workspaceTest(
  async () => {},
  async ({ endpoint, token }) => {
    connection = { endpoint, token };
  },
  false,
  { profile: null },
);

async function assertContained(heading: Locator, composer: Locator) {
  const text = await heading.boundingBox();
  const form = await composer.boundingBox();
  expect(text).not.toBeNull();
  expect(form).not.toBeNull();
  if (text && form) {
    expect(text.x).toBeGreaterThanOrEqual(form.x - 1);
    expect(text.x + text.width).toBeLessThanOrEqual(form.x + form.width + 1);
  }
}

test("built-in greetings fit the composer at each column width", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  if (!connection)
    throw new Error("Browser fixture did not supply a connection");
  const host = wsConnection(connection.endpoint, connection.token);
  const chat = page.getByRole("region", { name: "Chat", exact: true });
  const heading = chat.getByRole("heading", { level: 1 });
  const composer = chat
    .locator("form")
    .filter({ has: page.locator("textarea") });
  const periods = [
    ["morning", 9],
    ["afternoon", 14],
    ["evening", 21],
  ] as const;
  const viewport = page.viewportSize();
  const column = await chat.boundingBox();
  if (!viewport || !column)
    throw new Error("Conversation column is unavailable");
  const chrome = viewport.width - column.width;
  try {
    for (const voice of voiceChoices) {
      await host.call("settings.set", {
        scope: "user",
        key: "appearance.voice",
        value: voice.id,
      });
      for (const [period, hour] of periods) {
        await page.clock.setFixedTime(new Date(2026, 10, 28, hour));
        await page.reload();
        await expect(heading).toHaveText(
          resolveText(voice.id, `chat.greeting.${period}`),
        );
        await page.evaluate(() => document.fonts.ready.then(() => true));
        for (const width of [420, 560, 760]) {
          await page.setViewportSize({ width: chrome + width, height: 700 });
          await expect
            .poll(async () => (await chat.boundingBox())?.width)
            .toBe(width);
          await assertContained(heading, composer);
          expect(
            await chat.evaluate((element) =>
              [
                element,
                element.firstElementChild!,
                document.documentElement,
              ].every((node) => node.scrollWidth <= node.clientWidth + 1),
            ),
          ).toBe(true);
          if (width === 420 && voice.id === "femboy" && period === "morning") {
            expect(
              await heading.evaluate(
                (node) =>
                  node.getBoundingClientRect().height /
                  parseFloat(getComputedStyle(node).lineHeight),
              ),
            ).toBeCloseTo(2, 1);
          }
        }
      }
    }

    await page.clock.setFixedTime(new Date(2026, 10, 28, 9));
    await page.reload();
    await expect(heading).toHaveText(
      resolveText("femboy", "chat.greeting.morning"),
    );
    await page.keyboard.press("F1");
    const input = page.locator("dialog[open] input");
    await input.fill("Toggle Femboy Mode");
    await input.press("Enter");
    await expect(
      page.locator('canvas[data-animation="petals"]'),
    ).toBeAttached();
    for (const [width, height, size] of [
      [1000, 700, "narrow"],
      [1600, 1000, "wide"],
    ] as const) {
      await page.setViewportSize({ width, height });
      await assertContained(heading, composer);
      await page.screenshot({ path: `tmp/shots/greeting-femboy-${size}.png` });
    }
  } finally {
    host.close();
  }
});
