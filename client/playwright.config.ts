import { defineConfig } from "@playwright/test";

const port = Number(process.env.E2E_PORT ?? 7341);

export default defineConfig({
  testDir: "e2e",
  timeout: 30000,
  fullyParallel: false,
  workers: 1,
  reporter: [["list"]],
  expect: { toHaveScreenshot: { maxDiffPixelRatio: 0.01, animations: "disabled" } },
  use: { baseURL: `http://127.0.0.1:${port}`, trace: "off" },
  webServer: {
    command: "npm run build && npx tsx dev/fake-server.ts",
    url: `http://127.0.0.1:${port}/api/health`,
    reuseExistingServer: false,
    env: { PORT: String(port), FAKE_AUTO: "0" },
    timeout: 120000,
  },
  projects: [
    { name: "desktop", use: { viewport: { width: 1440, height: 900 } } },
    { name: "iphone", use: { viewport: { width: 393, height: 852 }, hasTouch: true, isMobile: true, deviceScaleFactor: 2 } },
  ],
});
