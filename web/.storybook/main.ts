import type { StorybookConfig } from "@storybook/react-vite";

const webRoot = new URL("..", import.meta.url).pathname;
const webSrc = new URL("../src", import.meta.url).pathname;
const resourcesDir = new URL("../../resources", import.meta.url).pathname;
const gearDir = new URL("../../resources/gear", import.meta.url).pathname;
const nodeModules = new URL("../node_modules", import.meta.url).pathname;

const config: StorybookConfig = {
  stories: ["../src/**/*.stories.@(ts|tsx)"],
  addons: ["msw-storybook-addon"],
  framework: {
    name: "@storybook/react-vite",
    options: {},
  },
  staticDirs: ["../public", "./public"],
  async viteFinal(viteConfig) {
    viteConfig.resolve ??= {};
    viteConfig.resolve.alias = {
      ...viteConfig.resolve.alias,
      "@web": webSrc,
      "@gear": gearDir,
      react: `${nodeModules}/react`,
      "react-dom": `${nodeModules}/react-dom`,
    };
    viteConfig.server ??= {};
    viteConfig.server.fs ??= {};
    const existingAllow = viteConfig.server.fs.allow ?? [];
    viteConfig.server.fs.allow = [...existingAllow, webRoot, resourcesDir];
    return viteConfig;
  },
};

export default config;
