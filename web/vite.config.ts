import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  // Tauri serves the build from its own scheme; WebKitGTK >= 2.42 ~ Safari 16.4 (ADR-02).
  build: { target: ["es2022", "safari16.4"] },
  server: {
    strictPort: true,
    // Dev only: the browser UI reaches a local `oly-server` (its default address) at /rpc.
    // The Origin stays http://localhost:5173, which a debug server accepts.
    proxy: { "/rpc": { target: "ws://127.0.0.1:7878", ws: true } },
  },
  test: {
    environment: "jsdom",
    // Some tests wait for several replies of up to 4 s each; a slow CI runner needs the room.
    testTimeout: 15_000,
    setupFiles: ["src/test/setup.ts"],
    // e2e/ runs under Playwright (`pnpm e2e`), not Vitest.
    include: ["src/**/*.test.{ts,tsx}", "scripts/**/*.test.mjs"],
  },
});
