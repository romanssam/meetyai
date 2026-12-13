import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./tests",
  outputDir: "../test-results",
  use: {
    baseURL: "http://127.0.0.1:1421",
    channel: process.env.PLAYWRIGHT_CHANNEL || (process.platform === "win32" ? "msedge" : undefined),
    viewport: { width: 1000, height: 780 },
  },
  webServer: {
    command: "npm run dev -- --port 1421",
    cwd: "..",
    url: "http://127.0.0.1:1421",
    reuseExistingServer: false,
  },
});
