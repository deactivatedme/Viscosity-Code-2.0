import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./e2e",
  reporter: process.env.CI ? [["github"], ["list"]] : "list",
  globalSetup: "./e2e/global-setup.ts",
  use: {
    browserName: "chromium",
    baseURL: "http://localhost:4173",
    viewport: { width: 1280, height: 800 },
  },
  workers: 1,
});
