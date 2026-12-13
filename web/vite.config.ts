import { defineConfig, loadEnv, type Plugin } from "vite";
import react from "@vitejs/plugin-react";

declare const process: {
  env: Record<string, string | undefined>;
  getBuiltinModule?: (id: string) => {
    execFileSync?: (cmd: string, args: string[], opts: Record<string, unknown>) => string;
  };
};

const webRoot = new URL(".", import.meta.url).pathname;
const webSrc = new URL("./src", import.meta.url).pathname;
const resourcesDir = new URL("../resources", import.meta.url).pathname;
const gearDir = new URL("../resources/gear", import.meta.url).pathname;
const nodeModules = new URL("./node_modules", import.meta.url).pathname;

function currentGitBranch(env: Record<string, string | undefined>): string | null {
  if (env.VERTFX_DEV_BRANCH) {
    return env.VERTFX_DEV_BRANCH;
  }
  try {
    const childProcess = process.getBuiltinModule?.("node:child_process");
    const out = childProcess?.execFileSync?.("git", ["rev-parse", "--abbrev-ref", "HEAD"], {
      cwd: webRoot,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    });
    return out?.trim() || null;
  } catch {
    return null;
  }
}

function devBranchTitlePlugin(
  enabled: boolean,
  env: Record<string, string | undefined>,
): Plugin | null {
  if (!enabled) return null;
  const branch = currentGitBranch(env);
  if (!branch) return null;
  const escaped = branch.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  return {
    name: "vertfx-dev-branch-title",
    transformIndexHtml(html) {
      return html.replace("<title>vertfx</title>", `<title>vertfx [${escaped}]</title>`);
    },
  };
}

// 開発時は `npm run dev` の画面から、起動中のサーバーの API と WebSocket を使う
export default defineConfig(({ command, mode }) => {
  const env = loadEnv(mode, webRoot, "");
  const backend = env.VERTFX_DEV_BACKEND || "http://127.0.0.1:8787";
  const wsBackend = backend.replace(/^http/, "ws");
  const titlePlugin = devBranchTitlePlugin(command === "serve", env);

  return {
    plugins: [react(), ...(titlePlugin ? [titlePlugin] : [])],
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
        "/api": backend,
        "/ws": { target: wsBackend, ws: true },
      },
    },
  };
});
