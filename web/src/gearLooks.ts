import type { Product } from "./api";

export type AmpSkin = "fender" | "marshall" | "default";
export type CabSkin = "marshall" | "default";

export interface GearNameParts {
  /** 一覧の検索・棚の値札・詳細パネルで使う表示名 */
  displayName: string;
  /** 銘板に出す短い機種名 */
  modelName: string;
  /** チャンネルや版などの副情報（銘板とは別に出す） */
  variant?: string;
}

const KNOWN_NAM_PARTS: Record<string, GearNameParts> = {
  "tim r fender twinverb norm bright": {
    displayName: "Twin Reverb（Norm Bright）",
    modelName: "Twin Reverb",
    variant: "Norm Bright",
  },
  "fender twinverb norm bright": {
    displayName: "Twin Reverb（Norm Bright）",
    modelName: "Twin Reverb",
    variant: "Norm Bright",
  },
  "tim r jcm2000 clean": {
    displayName: "JCM2000 Clean",
    modelName: "JCM2000",
    variant: "Clean",
  },
  "jcm2000 clean": {
    displayName: "JCM2000 Clean",
    modelName: "JCM2000",
    variant: "Clean",
  },
  "tim r jcm2000 crunch": {
    displayName: "JCM2000 Crunch",
    modelName: "JCM2000",
    variant: "Crunch",
  },
  "jcm2000 crunch": {
    displayName: "JCM2000 Crunch",
    modelName: "JCM2000",
    variant: "Crunch",
  },
};

const KNOWN_IR_PARTS: Record<string, GearNameParts> = {
  "01-greenback-sm57-a": {
    displayName: "1960AX · SM57",
    modelName: "1960AX",
    variant: "SM57",
  },
  "04-greenback-e606": {
    displayName: "1960AX · e606",
    modelName: "1960AX",
    variant: "e606",
  },
};

/** 製品名からアンプの外観を判定する（大文字小文字は無視）。 */
export function getAmpSkin(product?: Product): AmpSkin {
  if (!product || product.genre !== "amp") return "default";
  const name = product.name.toLowerCase();
  if (name.includes("fender") || name.includes("twin") || name.includes("deluxe")) {
    return "fender";
  }
  if (name.includes("jcm") || name.includes("marshall")) {
    return "marshall";
  }
  return "default";
}

/** 製品名からキャビネットの外観を判定する（大文字小文字は無視）。 */
export function getCabSkin(product?: Product): CabSkin {
  if (!product || product.genre !== "cab") return "default";
  const name = product.name.toLowerCase();
  if (name.includes("greenback")) {
    return "marshall";
  }
  return "default";
}

function splitParen(name: string): { base: string; paren?: string } {
  const m = /^(.+?)\s*[（(]([^）)]+)[）)]$/.exec(name.trim());
  if (!m) return { base: name.trim() };
  return { base: m[1].trim(), paren: m[2].trim() };
}

/** NAM モデル名を機種名とチャンネル・版に分ける。 */
export function parseNamName(rawName: string): GearNameParts {
  const key = rawName.trim().toLowerCase();
  const known = KNOWN_NAM_PARTS[key];
  if (known) return known;

  const stripped = rawName.replace(/^[A-Za-z0-9_-]+\s+[A-Za-z]\s+/, "").trim() || rawName;
  const strippedKnown = KNOWN_NAM_PARTS[stripped.toLowerCase()];
  if (strippedKnown) return strippedKnown;

  const { base, paren } = splitParen(stripped);
  return {
    displayName: stripped,
    modelName: base,
    variant: paren,
  };
}

/** IR 名をキャビ名とマイク表記に分ける。 */
export function parseIrName(rawName: string): GearNameParts {
  const key = rawName.trim().toLowerCase();
  const known = KNOWN_IR_PARTS[key];
  if (known) return known;

  if (key.includes("greenback")) {
    const mic = rawName
      .replace(/^\d+[-_]+/, "")
      .replace(/greenback[-_ ]*/i, "")
      .replace(/[-_]+/g, " ")
      .trim();
    return {
      displayName: mic ? `1960AX · ${mic}` : "1960AX",
      modelName: "1960AX",
      variant: mic || undefined,
    };
  }

  const formatted = rawName.replace(/^\d+[-_]+/, "").replace(/-/g, " ").trim() || rawName;
  return {
    displayName: formatted,
    modelName: formatted,
  };
}

/** IR 名から頭の番号を外し、読みやすいキャビ名に整形する。 */
export function formatIrName(rawName: string): string {
  return parseIrName(rawName).displayName;
}

/** 製品のフル表示名・銘板用機種名・副情報を返す。 */
export function getGearNameParts(product: Product): GearNameParts {
  if (product.id.startsWith("nam:")) return parseNamName(product.name);
  if (product.id.startsWith("ir:")) return parseIrName(product.name);
  const { base, paren } = splitParen(product.name);
  return {
    displayName: product.name,
    modelName: base,
    variant: paren,
  };
}

/** 製品一覧・詳細パネルで使う読みやすい表示名を返す。 */
export function getGearDisplayName(product: Product): string {
  return getGearNameParts(product).displayName;
}

/** 棚の副題を返す（IR は元の名前を残し、その他は製品の説明を使う）。 */
export function getGearShelfSubtitle(product: Product): string {
  if (product.id.startsWith("ir:")) return product.name;
  return product.subtitle;
}
