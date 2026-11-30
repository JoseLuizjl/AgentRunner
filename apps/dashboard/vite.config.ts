import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const target = process.env.AGENT_RUNNER_URL ?? "http://127.0.0.1:43871";
const token = process.env.AGENT_RUNNER_TOKEN ?? "";

export default defineConfig({
  plugins: [react()],
  build: { outDir: "dist", assetsDir: "assets", sourcemap: false },
  server: {
    proxy: {
      "/api": {
        target,
        changeOrigin: true,
        headers: token ? { Authorization: `Bearer ${token}` } : {},
      },
    },
  },
});
