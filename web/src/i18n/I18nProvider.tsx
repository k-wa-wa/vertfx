import type { ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { DEFAULT_LOCALE, getMessages } from "./catalogs";

export function I18nProvider({ children }: { children: ReactNode }) {
  return (
    <IntlProvider locale={DEFAULT_LOCALE} defaultLocale={DEFAULT_LOCALE} messages={getMessages()}>
      {children}
    </IntlProvider>
  );
}
