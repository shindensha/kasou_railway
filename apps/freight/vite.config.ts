import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Tauri の開発サーバ設定（ポート固定）。外部 CDN からは何も読み込まない（通信制限）。
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true, host: "127.0.0.1" },
  build: { target: "es2022", outDir: "dist", sourcemap: true },
});
