import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// 開発時は `npm run dev` の画面から、起動中のサーバー (8787) の API と WebSocket を使う
export default defineConfig({
  plugins: [react()],
  server: {
    host: true,
    proxy: {
      "/api": "http://127.0.0.1:8787",
      "/ws": { target: "ws://127.0.0.1:8787", ws: true },
    },
  },
});
