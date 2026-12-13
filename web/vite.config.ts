import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const webRoot = new URL(".", import.meta.url).pathname;
const webSrc = new URL("./src", import.meta.url).pathname;
const resourcesDir = new URL("../resources", import.meta.url).pathname;
const gearDir = new URL("../resources/gear", import.meta.url).pathname;
const nodeModules = new URL("./node_modules", import.meta.url).pathname;

// 開発時は `npm run dev` の画面から、起動中のサーバー (8787) の API と WebSocket を使う
export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      "@web": webSrc,
      "@gear": gearDir,
      react: `${nodeModules}/react`,
      "react-dom": `${nodeModules}/react-dom`,
    },
  },
  server: {
    host: true,
    fs: {
      allow: [webRoot, resourcesDir],
    },
    proxy: {
      "/api": "http://127.0.0.1:8787",
      "/ws": { target: "ws://127.0.0.1:8787", ws: true },
    },
  },
});
