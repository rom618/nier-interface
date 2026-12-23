import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

const target = process.env.VITE_API_TARGET ?? `http://${process.env.NIER_HTTP ?? "127.0.0.1:7340"}`;

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    proxy: {
      "/api": target,
      "/auth": target,
      "/preview": target,
    },
  },
  build: { target: "es2022", sourcemap: false },
  test: { environment: "node", include: ["src/**/*.test.ts", "e2e-live/forms/**/*.test.ts"] },
});
