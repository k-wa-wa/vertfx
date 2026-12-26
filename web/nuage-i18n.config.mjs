import { DEFAULT_HARDCODED_TEXT_RULES } from "@nuage/ui/intl";

/** @type {import('@nuage/ui/intl').NuageI18nConfig} */
// 同じ意味の文言は 1 つのキーにまとめ、字面が同じでも文脈・意味が異なるものは分ける（機械検査不可）。
export default {
  localesDir: "src/i18n/locales",
  supportedLocales: ["ja"],
  sourceLocale: "ja",
  generatedTypesFile: "src/i18n/generated/messageArgs.ts",
  srcDir: "src",
  i18nDir: "src/i18n",
  excludeDirs: ["src/stories", "src/mocks"],
  hardcodedText: {
    objectProperties: [
      ...DEFAULT_HARDCODED_TEXT_RULES.objectProperties,
      "portLabel",
      "subLabel",
    ],
    callNames: [
      ...DEFAULT_HARDCODED_TEXT_RULES.callNames,
      "showError",
      "setError",
      "setSystemError",
      "setWifiError",
      "setPoweroffError",
      "setPollError",
      "setCheckError",
    ],
    allow: [
      "vertfx",
      "Storybook",
      "1960AX",
      "ROCK",
      "JAZZ",
      "IN",
      "OUT",
      "SEND",
      "RTN",
      "LOOP SWITCHER",
      "BOOST",
    ],
  },
};
