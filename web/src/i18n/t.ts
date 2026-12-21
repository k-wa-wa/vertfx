import {
  createT as createCoreT,
  useT as useCoreT,
  type IntlFormatter,
  type MessageIdOf,
  type TranslateFn,
} from "@nuage/ui/intl";
import { createIntl, createIntlCache } from "react-intl";
import { DEFAULT_LOCALE, getMessages } from "./catalogs";
import type { MessageArgs } from "./generated/messageArgs";

// 動的キー組み立て（例: `settings.categories.${cat}Title`）は nuage-i18n-verify の未使用キー検査で落ちるため、
// 値で ID を選ぶときは `satisfies Record<X, MessageId>` の対応表を置き、引いてから t() に渡す。
export type MessageId = MessageIdOf<MessageArgs>;
export type NoArgMessageId = {
  [K in MessageId]: Record<string, never> extends MessageArgs[K] ? K : never;
}[MessageId];
export type TFunction = TranslateFn<MessageArgs>;

export function createT(intl: IntlFormatter): TFunction {
  return createCoreT<MessageArgs>(intl);
}

// 文言取得は t() / useT() のみを使う（src/i18n/ 外での formatMessage 等の直接呼び出しは禁止）。
export function useT(): TFunction {
  return useCoreT<MessageArgs>();
}

const intlCache = createIntlCache();
const staticIntl = createIntl(
  { locale: DEFAULT_LOCALE, messages: getMessages() },
  intlCache,
);

/** React ツリー外（API・純粋関数など）で使う翻訳関数 */
export const t: TFunction = createT(staticIntl);
