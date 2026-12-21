import "@fontsource/noto-sans-jp/400.css";
import "@fontsource/noto-sans-jp/500.css";
import "@fontsource/noto-sans-jp/600.css";
import "@fontsource/noto-sans-jp/700.css";
import "@nuage/ui/styles.css";
import "@xyflow/react/dist/style.css";
import "../src/style.css";
import "../src/gearFaces";
import "./preview.css";

import { NuageUIProvider, ToastProvider } from "@nuage/ui";
import type { Preview } from "@storybook/react-vite";
import { isCommonAssetRequest } from "msw";
import { setupWorker } from "msw/browser";
import { mswLoader } from "msw-storybook-addon/csf3";
import { useLayoutEffect, type ReactNode } from "react";
import { I18nProvider } from "../src/i18n/I18nProvider";
import { defaultHandlers } from "../src/mocks/handlers";

function isCommonStorybookRequest(request: Request): boolean {
  return /\.eot$|\.mdx$|sb-common-assets|__webpack_hmr|iframe\.html|sb-vite|@vite|@react-refresh|\/virtual:|\.stories\./.test(
    request.url,
  );
}

function StoryRootWrapper({ flowLayout, children }: { flowLayout: boolean; children: ReactNode }) {
  useLayoutEffect(() => {
    document.documentElement.classList.toggle("story-flow", flowLayout);
    return () => {
      document.documentElement.classList.remove("story-flow");
    };
  }, [flowLayout]);

  return (
    <I18nProvider>
      <NuageUIProvider>
        <ToastProvider duration={60000}>
          <div className="nui-app" data-theme="dark">
            {children}
          </div>
        </ToastProvider>
      </NuageUIProvider>
    </I18nProvider>
  );
}

const preview: Preview = {
  parameters: {
    layout: "fullscreen",
    backgrounds: { disable: true },
    viewport: {
      options: {
        mobile: {
          name: "スマホ",
          styles: { width: "390px", height: "844px" },
          type: "mobile",
        },
        desktop: {
          name: "PC",
          styles: { width: "1280px", height: "800px" },
          type: "desktop",
        },
        kiosk: {
          name: "kiosk",
          styles: { width: "800px", height: "480px" },
          type: "tablet",
        },
      },
    },
    msw: {
      handlers: defaultHandlers,
    },
  },
  loaders: [
    mswLoader(async () => {
      const worker = setupWorker(...defaultHandlers);
      await worker.start({
        quiet: true,
        serviceWorker: {
          url: "./mockServiceWorker.js",
        },
        onUnhandledRequest(request, print) {
          if (isCommonAssetRequest(request) || isCommonStorybookRequest(request)) {
            return;
          }
          const url = new URL(request.url);
          if (url.origin === window.location.origin && !url.pathname.startsWith("/api/")) {
            return;
          }
          print.error();
        },
      });
      return worker;
    }),
  ],
  decorators: [
    (Story, context) => (
      <StoryRootWrapper flowLayout={Boolean(context.parameters.flowLayout)}>
        <Story />
      </StoryRootWrapper>
    ),
  ],
};

export default preview;
