import { defineConfig } from "@playwright/test";
import { homedir } from "node:os";
import { join } from "node:path";

export default defineConfig({
  testDir: ".",
  testMatch: "*.spec.ts",
  outputDir: join(process.env.NIER_TEST_DIR ?? join(homedir(), ".cache/nier-test"), "results"),
  timeout: 300000,
  workers: 1,
  fullyParallel: false,
  reporter: [["list"]],
  globalSetup: "./global-setup.ts",
  use: {
    baseURL: `http://localhost:${process.env.NIER_TEST_VITE ?? "5173"}`,
    screenshot: "only-on-failure",
    trace: "retain-on-failure",
  },
  webServer: {
    command: `npx vite --port ${process.env.NIER_TEST_VITE ?? "5173"} --strictPort`,
    cwd: "..",
    url: `http://localhost:${process.env.NIER_TEST_VITE ?? "5173"}`,
    reuseExistingServer: true,
    env: { VITE_API_TARGET: `http://127.0.0.1:${process.env.NIER_TEST_PORT ?? "7349"}` },
  },
  projects: [
    { name: "desktop", use: { viewport: { width: 1440, height: 900 } } },
    {
      name: "iphone",
      grep: /@phone/,
      use: { viewport: { width: 393, height: 852 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2 },
    },
  ],
});
