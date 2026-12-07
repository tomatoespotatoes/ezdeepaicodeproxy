import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// The build is served by the gateway itself, from the same origin as /api, so
// there is no base path and no CORS to configure.
export default defineConfig({
  plugins: [react()],
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: ["chrome110", "edge110"],
    assetsInlineLimit: 8192,
  },
  server: {
    port: 5173,
    proxy: {
      "/api": "http://127.0.0.1:8788",
    },
  },
});
