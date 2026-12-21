import jaMessages from "./locales/ja.json";

export const DEFAULT_LOCALE = "ja" as const;

export function getMessages(): Record<string, string> {
  return jaMessages;
}
